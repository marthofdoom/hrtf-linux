//! Setup-time spectral processing of an HRIR set (never called on the audio thread):
//! solid-angle weights, the diffuse-field (DF) equalisation curve and its minimum-phase
//! FIR, and band-limited pink-weighted power used for level calibration.
//!
//! # Diffuse-field EQ (D-017)
//! 1. Every IR of the set (native rate) is transformed on a fine grid; `|H|^2` is averaged
//!    over BOTH ears and all directions with solid-angle weights ([`solid_angle_weights`]).
//! 2. The average is smoothed to 1/3 octave: Hann window in log2(f), full width 2/3 octave
//!    (equivalent rectangular bandwidth 1/3 octave), applied to the DF in dB, on a
//!    96-points-per-octave log grid.
//! 3. Low end: the measurement loudspeaker rolls off below ~150 Hz (MIT KEMAR: -3.9 dB at
//!    100 Hz, -14 dB at 60 Hz, -23.5 dB at 20 Hz re the 200-400 Hz plateau). Inverting the
//!    DF restores a flat magnitude there; the inversion depth is soft-capped at
//!    `lf_boost_cap_db` below the plateau (`lf_ref_hz`..2*`lf_ref_hz`), so a set whose LF
//!    falls toward -inf near DC never gets unbounded gain. See [`EqParams::lf_boost_cap_db`].
//! 4. Outside `[band_lo_hz, band_hi_hz]` the curve is held (raised-cosine blend over 1/3
//!    octave) at its band-edge value: no structure where nothing is measured or heard.
//! 5. `G = 1/sqrt(DF)` (equalised DF = 0 dB) is made minimum-phase (real cepstrum) at the
//!    GRAPH rate from the rate-independent curve, and cut where the remaining tail energy is
//!    below `fir_tail_db` (-100 dB) of the filter energy.
//!
//! ONE filter for all directions and both ears: ITD, ILD and every direction-dependent
//! (relative) cue is untouched. The renderer applies it once per ear to the summed HRTF
//! output, which is mathematically identical to convolving every IR with it (the
//! convolution is linear and the filter is the same for every source) but costs 2
//! single-channel convolutions instead of one per virtual source (the upmix has 39).

use crate::sofa::{HrirSet, SofaError, SourcePos};
use realfft::RealFftPlanner;

/// Diffuse-field EQ design parameters. Defaults documented per field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqParams {
    /// Smoothing bandwidth in octaves (equivalent rectangular bandwidth). Default 1/3.
    pub smoothing_oct: f64,
    /// Lower edge of the LF reference plateau; the reference level is the mean DF (dB)
    /// over `[lf_ref_hz, 2*lf_ref_hz]`. Default 200 Hz (above the KEMAR loudspeaker
    /// roll-off, below the first pinna/torso structure).
    pub lf_ref_hz: f64,
    /// Largest correction of a DF dip below the LF reference, dB (soft cap). Default 24.
    /// Justification: MIT KEMAR needs +14 dB at 60 Hz and +21 dB at 40 Hz to be flat;
    /// below ~40 Hz its 512-tap (11.6 ms) IRs are dominated by DC offset/truncation
    /// (per-direction spread p1..p99 -6..+3 dB at 40 Hz, -10..+4.5 dB at 20 Hz), so
    /// further boost only equalises measurement error. 24 dB (D-017): flat (< 0.5 dB) down to
    /// 20 Hz (KEMAR: -0.4 dB at 20 Hz, -0.2 dB at 40 Hz, -0.15 dB at 50 Hz), 9175 taps at
    /// 48 kHz (20 dB: -3.3 dB at 20 Hz, 5784 taps). The stereo path does
    /// not depend on it below ~150 Hz (LF direct path, D-019).
    pub lf_boost_cap_db: f64,
    /// Softness of the cap, dB (softplus knee). Default 1.
    pub cap_softness_db: f64,
    /// Band of interest. Defaults 20 Hz .. 20 kHz.
    pub band_lo_hz: f64,
    pub band_hi_hz: f64,
    /// EQ FIR is cut where the remaining tail energy is below this, dB re its total
    /// energy. Default -100 (far below the -60 dB lead trim and -72 dB resample spill).
    pub fir_tail_db: f64,
}

impl Default for EqParams {
    fn default() -> Self {
        EqParams {
            smoothing_oct: 1.0 / 3.0,
            lf_ref_hz: 200.0,
            lf_boost_cap_db: 24.0,
            cap_softness_db: 1.0,
            band_lo_hz: 20.0,
            band_hi_hz: 20000.0,
            fir_tail_db: -100.0,
        }
    }
}

/// Solid-angle weight of every measurement (sum 1), dataset-agnostic.
///
/// Spherical Voronoi areas estimated by assignment: 2^17 Fibonacci-lattice points
/// (quasi-uniform on the sphere) are each given to their nearest measurement. Points
/// farther from every measurement than the largest nearest-neighbour spacing of the grid
/// are outside the measured region (MIT KEMAR: below -50° elevation) and are dropped, so
/// the lowest ring is not credited with the whole unmeasured cap; boundary rings still
/// get up to one grid step beyond them. For MIT KEMAR the per-ring totals agree with the
/// analytic ring bands to < 4 % except the -40° ring (+39 %, it covers -45..-50° too).
/// Per-point sampling noise is about ±10 % (≈ 160 lattice points per measurement); the
/// DF average over 1420 IRs is insensitive to it.
pub fn solid_angle_weights(pos: &[SourcePos]) -> Vec<f64> {
    let m = pos.len();
    if m == 0 {
        return Vec::new();
    }
    if m == 1 {
        return vec![1.0];
    }
    let u: Vec<[f64; 3]> = pos.iter().map(SourcePos::unit).collect();
    let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Largest nearest-neighbour angular spacing (as a cosine: the smallest max-dot).
    let mut min_nn_dot = 1.0f64;
    for i in 0..m {
        let mut best = -2.0f64;
        for j in 0..m {
            if i != j {
                best = best.max(dot(&u[i], &u[j]));
            }
        }
        min_nn_dot = min_nn_dot.min(best);
    }
    const K: usize = 1 << 17;
    let golden = std::f64::consts::PI * (1.0 + 5f64.sqrt());
    let mut count = vec![0u64; m];
    for i in 0..K {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / K as f64;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let ph = golden * (i as f64 + 0.5);
        let s = [r * ph.cos(), r * ph.sin(), z];
        let mut best = (0usize, -2.0f64);
        for (j, uj) in u.iter().enumerate() {
            let d = dot(&s, uj);
            if d > best.1 {
                best = (j, d);
            }
        }
        if best.1 >= min_nn_dot - 1e-12 {
            count[best.0] += 1;
        }
    }
    let total: u64 = count.iter().sum();
    if total == 0 {
        return vec![1.0 / m as f64; m];
    }
    count.iter().map(|&c| c as f64 / total as f64).collect()
}

/// Log-frequency curve of the measured DF and of the EQ derived from it.
/// Rate-independent: evaluated at any graph rate by [`DiffuseCurve::eq_db`].
#[derive(Debug, Clone)]
pub struct DiffuseCurve {
    params: EqParams,
    /// Grid, log2(Hz), uniform.
    log2f: Vec<f64>,
    /// Smoothed measured DF power, dB (equalised set: 0 dB).
    df_db: Vec<f64>,
    /// EQ amplitude, dB (`G = 1/sqrt(DF_capped)`).
    eq_db: Vec<f64>,
    /// LF reference level of the measured DF, dB.
    ref_db: f64,
    /// Native rate of the set the curve was measured on.
    native_rate: f64,
}

const PPO: f64 = 96.0;
const GRID_LO_HZ: f64 = 10.0;

fn interp(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    let n = xs.len();
    if n == 0 {
        return 0.0;
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[n - 1] {
        return ys[n - 1];
    }
    // Uniform grid.
    let step = (xs[n - 1] - xs[0]) / (n - 1) as f64;
    let t = (x - xs[0]) / step;
    let i = (t.floor() as usize).min(n - 2);
    let a = t - i as f64;
    ys[i] + a * (ys[i + 1] - ys[i])
}

fn proc_err(s: impl std::fmt::Display) -> SofaError {
    SofaError::Processing(s.to_string())
}

impl DiffuseCurve {
    /// Measure the DF of `set` (any rate; normally the native one) and derive the EQ.
    pub fn from_set(set: &HrirSet, p: &EqParams) -> Result<Self, SofaError> {
        if !(p.smoothing_oct > 0.0
            && p.lf_ref_hz > 0.0
            && p.lf_boost_cap_db >= 0.0
            && p.cap_softness_db > 0.0
            && p.band_lo_hz > 0.0
            && p.band_hi_hz > p.band_lo_hz
            && p.fir_tail_db < 0.0)
        {
            return Err(proc_err(format!("bad EQ parameters {p:?}")));
        }
        let fs = set.sample_rate();
        let n = set.ir_len();
        let nf = (16 * n.next_power_of_two()).max(8192);
        let mut planner = RealFftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(nf);
        let mut t = fft.make_input_vec();
        let mut c = fft.make_output_vec();
        let w = solid_angle_weights(set.positions());
        let mut p_lin = vec![0.0f64; nf / 2 + 1];
        for (m, &wm) in w.iter().enumerate() {
            if wm == 0.0 {
                continue;
            }
            for ear in 0..2 {
                t.fill(0.0);
                t[..n].copy_from_slice(set.ir(m, ear));
                fft.process(&mut t, &mut c).map_err(proc_err)?;
                for (acc, v) in p_lin.iter_mut().zip(&c) {
                    *acc += 0.5 * wm * v.norm_sqr();
                }
            }
        }
        let df = fs / nf as f64;
        let nyq = fs / 2.0;
        // Fine log grid by linear interpolation of the linear-frequency average.
        let g0 = GRID_LO_HZ.log2();
        let g1 = nyq.log2();
        let npts = ((g1 - g0) * PPO).floor() as usize + 1;
        if npts < 4 {
            return Err(proc_err("sample rate too low for DF grid"));
        }
        let log2f: Vec<f64> = (0..npts).map(|i| g0 + i as f64 / PPO).collect();
        let raw: Vec<f64> = log2f
            .iter()
            .map(|&lf| {
                let k = 2f64.powf(lf) / df;
                let i = (k.floor() as usize).min(p_lin.len() - 2);
                let a = k - i as f64;
                p_lin[i] + a * (p_lin[i + 1] - p_lin[i])
            })
            .collect();
        // Hann smoothing in log2 f, half-width = smoothing_oct (ERB = smoothing_oct), of
        // the DF in dB: unbiased on spectral slopes (power-domain averaging over-weights
        // the louder side of a slope; MIT KEMAR falls ~10 dB per 1/3 octave above 16 kHz,
        // which left the equalised 16/20 kHz bands at -2.3/-2.9 dB).
        let raw_db: Vec<f64> = raw.iter().map(|v| 10.0 * v.max(1e-300).log10()).collect();
        let hw = p.smoothing_oct;
        let span = (hw * PPO).ceil() as isize;
        let mut df_db = Vec::with_capacity(npts);
        for i in 0..npts as isize {
            let (mut s, mut ws) = (0.0f64, 0.0f64);
            for j in (i - span).max(0)..=(i + span).min(npts as isize - 1) {
                let d = (j - i) as f64 / PPO;
                if d.abs() >= hw {
                    continue;
                }
                let wt = 0.5 + 0.5 * (std::f64::consts::PI * d / hw).cos();
                s += wt * raw_db[j as usize];
                ws += wt;
            }
            df_db.push(if ws > 0.0 { s / ws } else { raw_db[i as usize] });
        }
        let (r0, r1) = (p.lf_ref_hz.log2(), (2.0 * p.lf_ref_hz).log2());
        let refs: Vec<f64> = log2f
            .iter()
            .zip(&df_db)
            .filter(|(lf, _)| **lf >= r0 && **lf <= r1)
            .map(|(_, v)| *v)
            .collect();
        if refs.is_empty() {
            return Err(proc_err("LF reference band outside the measured range"));
        }
        let ref_db = refs.iter().sum::<f64>() / refs.len() as f64;
        let floor = ref_db - p.lf_boost_cap_db;
        let k = p.cap_softness_db;
        // Softplus in dB: ~max(df, floor), smooth knee of width ~k.
        let capped: Vec<f64> = df_db
            .iter()
            .map(|&x| {
                let z = (x - floor) / k;
                floor + k * if z > 30.0 { z } else { z.exp().ln_1p() }
            })
            .collect();
        // Hold outside the band (raised-cosine blend over 1/3 octave beyond each edge).
        let hold = |v: &mut [f64], edge_hz: f64, below: bool| {
            let ge = edge_hz.log2();
            let ve = interp(&log2f, v, ge);
            for (x, lf) in v.iter_mut().zip(&log2f) {
                let tt = if below { ge - lf } else { lf - ge } * 3.0;
                let a = tt.clamp(0.0, 1.0);
                let a = 0.5 - 0.5 * (std::f64::consts::PI * a).cos();
                *x = (1.0 - a) * *x + a * ve;
            }
        };
        let mut capped = capped;
        hold(&mut capped, p.band_lo_hz, true);
        if p.band_hi_hz < nyq {
            hold(&mut capped, p.band_hi_hz, false);
        }
        let eq_db: Vec<f64> = capped.iter().map(|v| -v).collect();
        Ok(DiffuseCurve {
            params: *p,
            log2f,
            df_db,
            eq_db,
            ref_db,
            native_rate: fs,
        })
    }

    pub fn params(&self) -> &EqParams {
        &self.params
    }
    /// LF reference level of the measured (unequalised) DF, dB.
    pub fn ref_db(&self) -> f64 {
        self.ref_db
    }
    pub fn native_rate(&self) -> f64 {
        self.native_rate
    }
    /// Smoothed measured DF power at `f` Hz, dB (held outside the measured grid).
    pub fn df_db(&self, f: f64) -> f64 {
        interp(&self.log2f, &self.df_db, f.max(1e-3).log2())
    }
    /// EQ amplitude at `f` Hz, dB (held outside the measured grid).
    pub fn eq_db(&self, f: f64) -> f64 {
        interp(&self.log2f, &self.eq_db, f.max(1e-3).log2())
    }
    /// `|G(f)|^2`, linear.
    pub fn eq_pow(&self, f: f64) -> f64 {
        10f64.powf(self.eq_db(f) / 10.0)
    }

    /// Minimum-phase FIR of the EQ at `fs` (real-cepstrum method), cut at the tail
    /// threshold. Returns the taps and the energy dropped by the cut (dB re total).
    pub fn min_phase_fir(&self, fs: f64) -> Result<(Vec<f64>, f64), SofaError> {
        if !(fs.is_finite() && fs > 0.0) {
            return Err(proc_err(format!("bad sample rate {fs}")));
        }
        // 1.5 s period: cepstral aliasing of a ~0.2 s filter is negligible.
        let nf = ((1.5 * fs) as usize).next_power_of_two().max(1 << 14);
        let half = nf / 2;
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(nf);
        let inv = planner.plan_fft_inverse(nf);
        // log|G| on the rfft grid -> real cepstrum.
        let mut spec = inv.make_input_vec();
        for (k, s) in spec.iter_mut().enumerate() {
            let f = k as f64 * fs / nf as f64;
            let ln_mag = self.eq_db(f) / 20.0 * std::f64::consts::LN_10;
            *s = num_complex::Complex::new(ln_mag, 0.0);
        }
        let mut cep = inv.make_output_vec();
        inv.process(&mut spec, &mut cep).map_err(proc_err)?;
        cep.iter_mut().for_each(|v| *v /= nf as f64);
        // Fold to the causal part.
        for (i, v) in cep.iter_mut().enumerate() {
            if i == 0 || i == half {
                continue;
            }
            *v = if i < half { 2.0 * *v } else { 0.0 };
        }
        let mut cspec = fwd.make_output_vec();
        fwd.process(&mut cep, &mut cspec).map_err(proc_err)?;
        for c in cspec.iter_mut() {
            *c = c.exp();
        }
        cspec[0].im = 0.0;
        cspec[half].im = 0.0;
        let mut g = inv.make_output_vec();
        inv.process(&mut cspec, &mut g).map_err(proc_err)?;
        g.iter_mut().for_each(|v| *v /= nf as f64);
        let total: f64 = g.iter().map(|v| v * v).sum();
        if !(total.is_finite() && total > 0.0) {
            return Err(proc_err("EQ FIR design failed (non-finite)"));
        }
        let thr = total * 10f64.powf(self.params.fir_tail_db / 10.0);
        // Keep the shortest prefix whose remaining tail energy is <= thr (searched over
        // the first half; the second half is cepstral wrap and must be negligible).
        let mut tail = 0.0f64;
        let mut keep = half;
        for i in (0..half).rev() {
            tail += g[i] * g[i];
            if tail > thr {
                keep = i + 1;
                break;
            }
        }
        let wrap: f64 = g[half..].iter().map(|v| v * v).sum();
        let dropped = g[keep..].iter().map(|v| v * v).sum::<f64>();
        if wrap > thr {
            return Err(proc_err(format!(
                "EQ FIR does not decay within {half} samples (wrap {:.1} dB)",
                10.0 * (wrap / total).log10()
            )));
        }
        g.truncate(keep);
        Ok((g, 10.0 * (dropped.max(1e-300) / total).log10()))
    }
}

/// Band-limited pink-weighted power of IRs at one sample rate: the output/input power
/// ratio of an LTI filter driven by pink noise band-limited to `[lo, hi]`, optionally
/// through the DF EQ. Rate-independent by construction (an integral over Hz, the bins
/// carry the exact `∫ df/f` of their width), unlike the time-domain energy of a
/// resampled IR (which scales with 1/fs, finding H3).
pub struct PinkMeter {
    nf: usize,
    fft: std::sync::Arc<dyn realfft::RealToComplex<f64>>,
    t: Vec<f64>,
    c: Vec<num_complex::Complex<f64>>,
    /// Per-bin weight (pink density x EQ power), normalised so a unit impulse without EQ
    /// measures 1.
    w: Vec<f64>,
}

impl PinkMeter {
    /// `max_len`: longest IR to be measured. Bin spacing <= 1.5 Hz.
    pub fn new(
        fs: f64,
        max_len: usize,
        lo: f64,
        hi: f64,
        eq: Option<&DiffuseCurve>,
    ) -> Result<Self, SofaError> {
        if !(fs > 0.0 && lo > 0.0 && hi > lo) {
            return Err(proc_err("PinkMeter: bad band"));
        }
        let nf = max_len
            .next_power_of_two()
            .max((fs / 1.5) as usize)
            .next_power_of_two();
        let mut planner = RealFftPlanner::<f64>::new();
        let fft = planner.plan_fft_forward(nf);
        let df = fs / nf as f64;
        let hi = hi.min(fs / 2.0);
        let norm = (hi / lo).ln();
        let w = (0..=nf / 2)
            .map(|k| {
                let f = k as f64 * df;
                let a = (f - 0.5 * df).max(lo);
                let b = (f + 0.5 * df).min(hi);
                if b <= a {
                    0.0
                } else {
                    (b / a).ln() / norm * eq.map_or(1.0, |e| e.eq_pow(f))
                }
            })
            .collect();
        Ok(PinkMeter {
            nf,
            t: fft.make_input_vec(),
            c: fft.make_output_vec(),
            fft,
            w,
        })
    }

    /// Weighted power of one IR (linear; 1 = unity pink gain).
    pub fn power(&mut self, ir: &[f64]) -> Result<f64, SofaError> {
        if ir.len() > self.nf {
            return Err(proc_err("PinkMeter: IR longer than planned"));
        }
        self.t.fill(0.0);
        self.t[..ir.len()].copy_from_slice(ir);
        self.fft
            .process(&mut self.t, &mut self.c)
            .map_err(proc_err)?;
        Ok(self
            .c
            .iter()
            .zip(&self.w)
            .map(|(c, w)| c.norm_sqr() * w)
            .sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_set() -> Vec<SourcePos> {
        let mut v = vec![];
        for el in [-40.0f64, -20.0, 0.0, 20.0, 40.0, 60.0, 80.0] {
            let n = ((72.0 * el.to_radians().cos()).round() as usize).max(1);
            for i in 0..n {
                v.push(SourcePos {
                    azimuth_deg: 360.0 * i as f64 / n as f64,
                    elevation_deg: el,
                    distance_m: 1.0,
                });
            }
        }
        v
    }

    #[test]
    fn weights_sum_to_one_and_follow_ring_area() {
        let pos = ring_set();
        let w = solid_angle_weights(&pos);
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        // Equator ring: band -10..10 deg vs ring at 80: band 70..90 deg -> per-point
        // weight ratio = (band area / count) ratio.
        let per = |el: f64| -> f64 {
            let (s, c) = pos
                .iter()
                .zip(&w)
                .filter(|(p, _)| p.elevation_deg == el)
                .fold((0.0, 0usize), |(s, c), (_, w)| (s + w, c + 1));
            s / c as f64
        };
        let band = |lo: f64, hi: f64| hi.to_radians().sin() - lo.to_radians().sin();
        let n0 = pos.iter().filter(|p| p.elevation_deg == 0.0).count() as f64;
        let n40 = pos.iter().filter(|p| p.elevation_deg == 40.0).count() as f64;
        let want = (band(-10.0, 10.0) / n0) / (band(30.0, 50.0) / n40);
        let got = per(0.0) / per(40.0);
        assert!((got / want - 1.0).abs() < 0.1, "got {got} want {want}");
    }

    #[test]
    fn pink_meter_unit_impulse_and_rate_independence() {
        for fs in [44100.0, 48000.0, 96000.0] {
            let mut m = PinkMeter::new(fs, 1024, 20.0, 20000.0, None).unwrap();
            assert!((m.power(&[1.0]).unwrap() - 1.0).abs() < 1e-9);
            // 2-tap average (lowpass): analytic pink power is rate dependent in samples
            // but a delay is not: delayed impulse = 1.
            let mut d = vec![0.0; 300];
            d[299] = 0.5;
            assert!((m.power(&d).unwrap() - 0.25).abs() < 1e-9);
        }
    }
}
