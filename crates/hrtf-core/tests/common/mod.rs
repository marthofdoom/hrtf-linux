#![allow(dead_code)]
//! Shared test helpers.

use hrtf_core::{default_hrir_path, prepare, Hrtf, Renderer};
use std::sync::OnceLock;

pub const FS: f64 = 48000.0;

pub fn kemar() -> &'static Hrtf {
    static SET: OnceLock<Hrtf> = OnceLock::new();
    SET.get_or_init(|| prepare(&default_hrir_path(), FS).expect("load KEMAR .hrir"))
}

/// Deterministic white noise in [-amp, amp] (xorshift64*).
pub fn noise(n: usize, seed: u64, amp: f32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            let v = (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64;
            ((v * 2.0 - 1.0) as f32) * amp
        })
        .collect()
}

/// Run a renderer over whole signals (len must be a multiple of the block).
pub fn run(r: &mut Renderer, inputs: &[Vec<f32>]) -> (Vec<f32>, Vec<f32>) {
    let b = r.block();
    let n = inputs[0].len();
    assert_eq!(n % b, 0);
    let mut ol = vec![0.0; n];
    let mut or = vec![0.0; n];
    for k in 0..n / b {
        let refs: Vec<&[f32]> = inputs.iter().map(|x| &x[k * b..(k + 1) * b]).collect();
        r.process(
            &refs,
            &mut ol[k * b..(k + 1) * b],
            &mut or[k * b..(k + 1) * b],
        );
    }
    assert!(!r.fault());
    (ol, or)
}

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-300).log10()
}

/// First index with |x| > frac * max|x|.
pub fn onset(x: &[f64], frac: f64) -> usize {
    let m = x.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    x.iter().position(|v| v.abs() > frac * m).unwrap_or(0)
}

pub fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64) * (*v as f64)).sum()
}

/// Lag (samples) maximising the cross-correlation of l and r within ±maxlag.
/// Positive = left leads (right is a delayed copy of left).
pub fn itd_lag(l: &[f32], r: &[f32], maxlag: i64) -> i64 {
    let n = l.len() as i64;
    let mut best = (0i64, f64::NEG_INFINITY);
    for lag in -maxlag..=maxlag {
        let mut s = 0.0f64;
        for i in 0..n {
            let j = i + lag;
            if j >= 0 && j < n {
                s += l[i as usize] as f64 * r[j as usize] as f64;
            }
        }
        if s > best.1 {
            best = (lag, s);
        }
    }
    best.0
}

/// Equalised full-length IR (HRIR * DF EQ) of measurement `m`, `ear`, times `gain`.
pub fn composite(m: usize, ear: usize, gain: f64) -> Vec<f64> {
    kemar()
        .composite_ir(m, ear)
        .into_iter()
        .map(|v| v * gain)
        .collect()
}

/// `y += x * h` (exact f64 FFT convolution, truncated to y.len()).
pub fn conv_add(x: &[f32], h: &[f64], y: &mut [f64]) {
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let c = hrtf_core::conv::convolve_f64(&xd, h);
    for (a, b) in y.iter_mut().zip(c) {
        *a += b;
    }
}

/// Config without the stereo LF split (for exact-convolution comparisons).
pub fn cfg_nosplit(layout: hrtf_core::Layout, upmix: bool, b: usize) -> hrtf_core::RenderConfig {
    let mut c = hrtf_core::RenderConfig::new(layout, upmix, b);
    c.lf_crossover_hz = 0.0;
    c
}

/// Peak of |x|.
pub fn peak(x: &[f64]) -> f64 {
    x.iter().fold(0.0f64, |m, v| m.max(v.abs()))
}

/// RBJ biquad (f64), for the causal audibility weighting below.
#[derive(Clone, Copy)]
struct Bq {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Bq {
    fn new(highpass: bool, fc: f64) -> Self {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let w = 2.0 * std::f64::consts::PI * fc / FS;
        let (sn, cs) = w.sin_cos();
        let al = sn / (2.0 * q);
        let a0 = 1.0 + al;
        let b1 = if highpass {
            (1.0 + cs) / a0
        } else {
            (1.0 - cs) / a0
        };
        let b = if highpass {
            [b1 * 0.5, -b1, b1 * 0.5]
        } else {
            [b1 * 0.5, b1, b1 * 0.5]
        };
        Bq {
            b,
            a: [-2.0 * cs / a0, (1.0 - al) / a0],
            z: [0.0; 2],
        }
    }
    fn tick(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Causal "audibility" weighting for spurious-energy metrics: 200 Hz high-pass and
/// 12 kHz low-pass, each 4th order (two Butterworth-2 sections, Linkwitz-Riley 4).
/// Removes the sub-200 Hz and >12 kHz regions where the DF EQ's large corrections
/// (+31 dB LF cap, HF edge boost) lift inaudible modulation products.
pub fn weight_200_12k(x: &[f32]) -> Vec<f32> {
    let mut f = [
        Bq::new(true, 200.0),
        Bq::new(true, 200.0),
        Bq::new(false, 12000.0),
        Bq::new(false, 12000.0),
    ];
    x.iter()
        .map(|v| {
            let mut y = *v as f64;
            for s in f.iter_mut() {
                y = s.tick(y);
            }
            y as f32
        })
        .collect()
}

/// Spurious (non-f0) energy of a Hann-windowed signal, dB relative to total.
pub fn spurious_db(y: &[f32], f0: f64, half_bw_hz: f64) -> f64 {
    use std::f64::consts::PI;
    let n = y.len();
    let yw: Vec<f64> = y
        .iter()
        .enumerate()
        .map(|(i, a)| *a as f64 * (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()))
        .collect();
    let total: f64 = yw.iter().map(|v| v * v).sum();
    let df = FS / n as f64;
    let k0 = ((f0 - half_bw_hz) / df).floor() as usize;
    let k1 = ((f0 + half_bw_hz) / df).ceil() as usize;
    let mut band = 0.0;
    for k in k0..=k1 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        let wk = 2.0 * PI * k as f64 / n as f64;
        let (mut c, mut s) = (1.0f64, 0.0f64);
        let (cw, sw) = (wk.cos(), wk.sin());
        for v in &yw {
            re += v * c;
            im -= v * s;
            let nc = c * cw - s * sw;
            s = s * cw + c * sw;
            c = nc;
        }
        band += 2.0 * (re * re + im * im) / n as f64;
    }
    10.0 * ((total - band).max(total * 1e-30) / total).log10()
}
