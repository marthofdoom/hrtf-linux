//! Setup-time pinna-detail scaling (D-130..D-133; DESIGN-personalise aspect 3,
//! "elevation-cue strength"). Never called on the audio thread.
//!
//! Each HRIR (every direction, every ear) is split in the log-magnitude domain into a
//! smooth envelope `E` (log-domain fractional-octave mean, unbiased on slopes such as
//! the far-ear head shadow; `smooth_oct` octaves
//! full width) and the detail `D = ln|H| - E`. The new magnitude is
//! `ln|H'| = E + (1 - w(f) + w(f) s) D`, with `w` a raised-cosine ramp in log frequency
//! from 0 below [`RAMP_LO_HZ`] to 1 above [`RAMP_HI_HZ`] (and back to 0 at the top,
//! [`TOP_LO_HZ`]..[`TOP_HI_HZ`], off the anti-alias band edge): low-frequency structure and the
//! broad head-shadow tilt (the ILD cue, carried by `E`) are untouched; only the fine
//! high-frequency pinna notches/peaks are scaled by `s`.
//!
//! Each IR's total energy is then restored exactly by a smooth gain on the scaled band
//! (`ln|G| += c w`, `c` solved per IR): broadband ILD and per-ear level are unchanged,
//! the detail is only redistributed inside the band.
//!
//! The correction is cepstrally liftered to quefrencies < 1 ms ([`LIFTER_HI_MS`]), so it
//! acts on the pinna-scale structure (features >= ~1 kHz wide) and stays short.
//!
//! Phase: `arg H' = minphase(|H'|) + (arg H - minphase(|H|))`, i.e. the original excess
//! phase (delay, ITD, allpass part) is kept and only the minimum-phase part is swapped.
//! Because the Hilbert transform is linear this equals `H' = H G`, with `G` the
//! MINIMUM-PHASE filter whose log magnitude is `(s - 1) w D`: the transform is a
//! per-IR minimum-phase correction (no delay of its own), designed by the real cepstrum.
//!
//! ITD: being minimum-phase, `G` (and the energy gain) has a small low-frequency group
//! delay of its own (the Hilbert pair of its HF change), different per ear: the LF ITD
//! grows by up to 12 us (KEMAR, s = 0, az 135: 401 -> 413 us; az 90 +10.6 us; s = 0.5
//! <= 9 us; az 0 / 180 / median plane 0 by symmetry). Onsets and the lead trim are
//! unchanged. Cancelling it with an LF phase term was tried and rejected: its two-sided
//! kernel puts pre-onset energy above the -60 dB lead-trim threshold (+17 samples
//! latency at 48 kHz); a causal fractional allpass delays HF by several samples. D-132.
//!
//! No truncation: FFT length >= 8x the IR length, zero padded; the output is cut only
//! where the remaining tail of EVERY IR is below [`TAIL_DB`] of that IR's own energy
//! (the IR may get a little longer). A set where that does not hold is an error.
//!
//! Frequency scaling (`pinna_freq_scale` f, pinna size; D-163..D-165; DESIGN-personalise
//! aspect 2): the detail is also warped, `D'(w) = D(w / f)` (f > 1 = smaller pinna,
//! features move up). With both knobs the new magnitude is
//! `ln|H'| = E + (1 - w) D + w s v(w / f) D(w / f)` (freq-scale first, then strength), i.e.
//! the correction is `ln|G| = w (s v(w/f) D(w/f) - D)`; `v` fades the SOURCE out above the
//! top edge ([`TOP_HI_HZ`] .. Nyquist), where no measured detail exists (f < 1 reads above
//! 20 kHz: the band there is left at the envelope). `D(w/f)` is interpolated linearly
//! between bins (FFT grid ~11 Hz at 44.1 kHz). For f = 1 the code path is the original one,
//! so `pinna_strength` alone is bit-identical to before. Envelope, energy, lifter, phase
//! and tail cut are shared with the strength transform.
//!
//! `s = 1, f = 1` is the identity and is never computed ([`PinnaParams::is_identity`]): the
//! caller skips the transform, so the default output is bit-identical to before.

use crate::sofa::{HrirSet, SofaError};
use realfft::RealFftPlanner;

/// Detail scaling starts above this frequency (Hz).
pub const RAMP_LO_HZ: f64 = 2500.0;
/// Detail scaling is complete above this frequency (Hz).
pub const RAMP_HI_HZ: f64 = 5000.0;
/// Detail scaling fades out from here (Hz) ...
pub const TOP_LO_HZ: f64 = 16000.0;
/// ... and is off above this (Hz).
pub const TOP_HI_HZ: f64 = 20000.0;
/// Cepstral lifter of the correction `ln|G|`: kept below LIFTER_LO_MS quefrency, raised-cosine
/// taper to zero at LIFTER_HI_MS. Pinna notches/peaks are a few kHz wide (quefrency
/// < 0.5 ms); the finer ripple of a hard-cut measured IR (KEMAR: 11.6 ms, its last 32
/// samples hold up to -25 dB of the energy) is left as measured. Without the lifter the
/// correction rings for the IR's whole length (KEMAR s=0: tail -55 dB at 4N).
pub const LIFTER_LO_MS: f64 = 0.5;
pub const LIFTER_HI_MS: f64 = 1.0;
/// Largest energy the output cut may drop, dB re each IR's own energy.
pub const TAIL_DB: f64 = -100.0;
/// Allowed range of `smooth_oct`.
pub const SMOOTH_OCT_RANGE: (f64, f64) = (0.1, 3.0);
/// Default envelope smoothing, octaves (full width). See D-131.
pub const DEFAULT_SMOOTH_OCT: f64 = 1.5;
/// Allowed range of `freq_scale` (`pinna_freq_scale`).
pub const FREQ_SCALE_RANGE: (f64, f64) = (0.8, 1.25);

/// Pinna-detail scaling parameters. Default = identity (strength 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinnaParams {
    /// `s` in [0, 1]: 1 = the measured set (default, transform skipped), 0 = only the
    /// smooth envelope above ~5 kHz.
    pub strength: f64,
    /// Envelope smoothing width, octaves (full width of the log-magnitude mean).
    pub smooth_oct: f64,
    /// `f` in [0.8, 1.25]: frequency scale of the detail, `D'(w) = D(w / f)`; 1 = measured
    /// (default), > 1 = smaller pinna (notches/peaks move up by f).
    pub freq_scale: f64,
}

impl Default for PinnaParams {
    fn default() -> Self {
        PinnaParams {
            strength: 1.0,
            smooth_oct: DEFAULT_SMOOTH_OCT,
            freq_scale: 1.0,
        }
    }
}

impl PinnaParams {
    /// Loud range check; the message names the allowed ranges.
    pub fn validate(&self) -> Result<(), String> {
        if !(self.strength.is_finite() && (0.0..=1.0).contains(&self.strength)) {
            return Err(format!(
                "pinna_strength {} out of range: allowed 0.0..=1.0 (1.0 = measured HRTF, default)",
                self.strength
            ));
        }
        let (lo, hi) = SMOOTH_OCT_RANGE;
        if !(self.smooth_oct.is_finite() && (lo..=hi).contains(&self.smooth_oct)) {
            return Err(format!(
                "pinna_smooth_oct {} out of range: allowed {lo}..={hi} octaves (default {DEFAULT_SMOOTH_OCT})",
                self.smooth_oct
            ));
        }
        let (lo, hi) = FREQ_SCALE_RANGE;
        if !(self.freq_scale.is_finite() && (lo..=hi).contains(&self.freq_scale)) {
            return Err(format!(
                "pinna_freq_scale {} out of range: allowed {lo}..={hi} (1.0 = measured pinna, default; >1 = smaller pinna)",
                self.freq_scale
            ));
        }
        Ok(())
    }

    /// `strength == 1` and `freq_scale == 1`: the transform is skipped entirely
    /// (bit-identical default).
    pub fn is_identity(&self) -> bool {
        self.strength == 1.0 && self.freq_scale == 1.0
    }
}

/// What the transform did, for logging and evidence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinnaReport {
    pub params: PinnaParams,
    /// False when skipped (identity).
    pub applied: bool,
    pub from_len: usize,
    pub to_len: usize,
    /// Worst energy dropped by the output cut, dB re the IR's own energy (<= TAIL_DB).
    pub worst_tail_db: f64,
    /// Wall time of the transform, ms.
    pub ms: f64,
}

impl PinnaReport {
    pub fn identity(params: PinnaParams, len: usize) -> Self {
        PinnaReport {
            params,
            applied: false,
            from_len: len,
            to_len: len,
            worst_tail_db: f64::NEG_INFINITY,
            ms: 0.0,
        }
    }
}

fn perr(s: impl std::fmt::Display) -> SofaError {
    SofaError::Processing(format!("pinna: {s}"))
}

/// Weight of the detail scaling at `f` Hz: 0 below RAMP_LO, 1 from RAMP_HI to TOP_LO,
/// back to 0 at TOP_HI (raised cosines in log2 f). The top fade keeps the transform off
/// the measurement's anti-alias roll-off (KEMAR > 20 kHz), where the "detail" is the
/// band edge and filling it would boost pre-onset measurement noise near Nyquist.
/// `nyq` caps the top edges for low rates (TOP_LO <= 0.75 nyq, TOP_HI <= 0.95 nyq).
pub fn ramp(f: f64, nyq: f64) -> f64 {
    let rc = |x: f64, a: f64, b: f64| {
        let t = ((x / a).log2() / (b / a).log2()).clamp(0.0, 1.0);
        0.5 - 0.5 * (std::f64::consts::PI * t).cos()
    };
    if f <= RAMP_LO_HZ {
        return 0.0;
    }
    let (tl, th) = (TOP_LO_HZ.min(0.75 * nyq), TOP_HI_HZ.min(0.95 * nyq));
    rc(f, RAMP_LO_HZ, RAMP_HI_HZ) * (1.0 - rc(f, tl, th))
}

/// Validity of the warp source at `f` Hz: 1 up to the ramp's top edge (TOP_HI, capped
/// at 0.95 Nyquist), raised cosine (log f) to 0 at Nyquist, 0 above.
fn src_fade(f: f64, nyq: f64) -> f64 {
    let th = TOP_HI_HZ.min(0.95 * nyq);
    if f <= th {
        1.0
    } else if f >= nyq {
        0.0
    } else {
        let t = (f / th).log2() / (nyq / th).log2();
        0.5 + 0.5 * (std::f64::consts::PI * t).cos()
    }
}

/// Newton solve of `fixed + sum q0 exp(2 c b) = target` for `c` (convex, monotone in c for
/// b > 0). Error unless the final relative residual is <= 1e-9 (non-finite, df <= 0 or
/// no convergence in 50 iterations all end here).
pub(crate) fn energy_gain(fixed: f64, q0s: &[(f64, f64)], target: f64) -> Result<f64, String> {
    let eval = |c: f64| {
        let (mut f, mut df) = (fixed, 0.0f64);
        for &(q0, b) in q0s {
            let q = q0 * (2.0 * c * b).exp();
            f += q;
            df += 2.0 * b * q;
        }
        (f, df)
    };
    let mut c = 0.0f64;
    for _ in 0..50 {
        let (f, df) = eval(c);
        if !(df > 0.0 && f.is_finite()) {
            break;
        }
        let step = (f - target) / df;
        c -= step;
        if step.abs() < 1e-10 {
            break;
        }
    }
    let (f, _) = eval(c);
    let rel = ((f - target) / target).abs();
    if !(c.is_finite() && rel <= 1e-9) {
        return Err(format!("c {c}, residual {rel:.3e} re target"));
    }
    Ok(c)
}

/// Linear interpolation of `v` at fractional index `x` (0 beyond the end).
fn lerp(v: &[f64], x: f64) -> f64 {
    let i = x.floor() as usize;
    let t = x - i as f64;
    if i + 1 < v.len() {
        v[i] * (1.0 - t) + v[i + 1] * t
    } else if i + 1 == v.len() && t == 0.0 {
        v[i]
    } else {
        0.0
    }
}

/// Apply the transform to every IR of `set` (any rate). `s == 1` returns a clone and an
/// identity report without computing anything.
pub fn scale_pinna(set: &HrirSet, p: &PinnaParams) -> Result<(HrirSet, PinnaReport), SofaError> {
    p.validate().map_err(perr)?;
    let n = set.ir_len();
    if p.is_identity() {
        return Ok((set.clone(), PinnaReport::identity(*p, n)));
    }
    let t0 = std::time::Instant::now();
    let fs = set.sample_rate();
    let nf = (8 * n).next_power_of_two().max(1024);
    let half = nf / 2;
    let mut planner = RealFftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(nf);
    let inv = planner.plan_fft_inverse(nf);
    let mut t = fwd.make_input_vec();
    let mut spec = fwd.make_output_vec();
    let mut lspec = inv.make_input_vec();
    let mut cep = inv.make_output_vec();
    let mut gspec = fwd.make_output_vec();
    let nb = half + 1;
    let bin_hz = fs / nf as f64;
    // Per-bin smoothing window [lo, hi) (inclusive lo, exclusive hi) and ramp weight.
    let hw = 2f64.powf(p.smooth_oct / 2.0);
    let win: Vec<(usize, usize)> = (0..nb)
        .map(|k| {
            // Symmetric in log f: near Nyquist the window shrinks instead of being
            // clipped on one side (a one-sided window is biased on the roll-off).
            let f = k as f64 * bin_hz;
            let r = if f > 0.0 { hw.min(fs / 2.0 / f) } else { 1.0 };
            let lo = ((f / r / bin_hz).ceil() as usize).min(k);
            let hi = (((f * r / bin_hz).floor() as usize) + 1).clamp(k + 1, nb);
            (lo, hi)
        })
        .collect();
    let wr: Vec<f64> = (0..nb).map(|k| ramp(k as f64 * bin_hz, fs / 2.0)).collect();
    let k0 = wr.iter().position(|&w| w > 0.0).unwrap_or(nb);
    // Frequency warp (f != 1): source bin position k / f and its validity fade v.
    let warp = p.freq_scale != 1.0;
    let src_fade: Vec<f64> = (0..nb)
        .map(|k| src_fade(k as f64 * bin_hz / p.freq_scale, fs / 2.0))
        .collect();
    let mut dvec = vec![0.0f64; nb];
    // Lifter on the real cepstrum (symmetric in n), quefrency in ms.
    let lifter: Vec<f64> = (0..nf)
        .map(|i| {
            let q = i.min(nf - i) as f64 / fs * 1e3;
            if q <= LIFTER_LO_MS {
                1.0
            } else if q >= LIFTER_HI_MS {
                0.0
            } else {
                let t = (q - LIFTER_LO_MS) / (LIFTER_HI_MS - LIFTER_LO_MS);
                0.5 + 0.5 * (std::f64::consts::PI * t).cos()
            }
        })
        .collect();
    // One-sided bin multiplicity for energy sums.
    let mult = |k: usize| if k == 0 || k == half { 1.0 } else { 2.0 };
    // Liftered ramp: its cepstrum (cep_b) and bins (bk), shared by every IR.
    for (l, w) in lspec.iter_mut().zip(&wr) {
        *l = num_complex::Complex::new(*w, 0.0);
    }
    let mut cep_b = inv.make_output_vec();
    inv.process(&mut lspec, &mut cep_b).map_err(perr)?;
    for (v, l) in cep_b.iter_mut().zip(&lifter) {
        *v *= l / nf as f64;
    }
    t.copy_from_slice(&cep_b);
    fwd.process(&mut t, &mut gspec).map_err(perr)?;
    let bk: Vec<f64> = gspec.iter().map(|c| c.re).collect();
    let mut pre = vec![0.0f64; nb + 1];
    let mut q0s = vec![(0.0f64, 0.0f64); nb];
    let mut outs: Vec<(Vec<f64>, f64)> = Vec::with_capacity(set.len() * 2);
    let mut keep = 0usize;
    for m in 0..set.len() {
        for ear in 0..2 {
            t.fill(0.0);
            t[..n].copy_from_slice(set.ir(m, ear));
            fwd.process(&mut t, &mut spec).map_err(perr)?;
            let pmax = spec.iter().map(|c| c.norm_sqr()).fold(0.0f64, f64::max);
            if !(pmax.is_finite() && pmax > 0.0) {
                // Silent IR: nothing to scale.
                outs.push((set.ir(m, ear).to_vec(), 0.0));
                continue;
            }
            // Floor (-100 dB re the peak bin) guards the logarithm and keeps isolated
            // deep nulls from dragging the log-domain envelope down.
            let floor = pmax * 1e-10;
            pre[0] = 0.0;
            for k in 0..nb {
                pre[k + 1] = pre[k] + 0.5 * spec[k].norm_sqr().max(floor).ln();
            }
            // log|G| = (s - 1) w D, D = ln|H| - E, E = 0.5 ln(mean power in window);
            // warped: log|G| = w (s v D(k/f) - D).
            let detail = |k: usize| {
                let (lo, hi) = win[k];
                let e = (pre[hi] - pre[lo]) / (hi - lo) as f64;
                0.5 * spec[k].norm_sqr().max(floor).ln() - e
            };
            if warp {
                for (k, d) in dvec.iter_mut().enumerate() {
                    *d = detail(k);
                }
            }
            for (k, l) in lspec.iter_mut().enumerate() {
                let g = if k < k0 {
                    0.0
                } else if !warp {
                    (p.strength - 1.0) * wr[k] * detail(k)
                } else {
                    let src = src_fade[k] * lerp(&dvec, k as f64 / p.freq_scale);
                    wr[k] * (p.strength * src - dvec[k])
                };
                *l = num_complex::Complex::new(g, 0.0);
            }
            // Real cepstrum, liftered: A = liftered (s - 1) w D on the bins.
            inv.process(&mut lspec, &mut cep).map_err(perr)?;
            for (v, l) in cep.iter_mut().zip(&lifter) {
                *v *= l / nf as f64;
            }
            t.copy_from_slice(&cep);
            fwd.process(&mut t, &mut gspec).map_err(perr)?;
            // Energy preservation: ln|G| = A + c B with B the liftered ramp (smooth, so
            // the IR's total energy, hence the broadband ILD, is kept exactly; the detail
            // is redistributed within the scaled band). Newton on c (convex, monotone).
            let target: f64 = (0..nb).map(|k| mult(k) * spec[k].norm_sqr()).sum();
            // q0 = weighted power after A; bins with B == 0 are a constant.
            let (mut fixed, mut act) = (0.0f64, 0usize);
            for k in 0..nb {
                let q0 = mult(k) * spec[k].norm_sqr() * (2.0 * gspec[k].re).exp();
                if bk[k].abs() < 1e-12 {
                    fixed += q0;
                } else {
                    q0s[act] = (q0, bk[k]);
                    act += 1;
                }
            }
            let c = energy_gain(fixed, &q0s[..act], target).map_err(|e| {
                perr(format!(
                    "energy normalisation failed (m {m}, ear {ear}): {e}"
                ))
            })?;
            // Fold to causal -> minimum-phase G = exp(FFT(c_mp)).
            for (i, (v, b)) in cep.iter_mut().zip(&cep_b).enumerate() {
                *v += c * b;
                if i != 0 && i != half {
                    *v = if i < half { 2.0 * *v } else { 0.0 };
                }
            }
            fwd.process(&mut cep, &mut gspec).map_err(perr)?;
            for (l, (h, g)) in lspec.iter_mut().zip(spec.iter().zip(&gspec)) {
                *l = h * g.exp();
            }
            lspec[0].im = 0.0;
            lspec[half].im = 0.0;
            inv.process(&mut lspec, &mut t).map_err(perr)?;
            t.iter_mut().for_each(|v| *v /= nf as f64);
            let total: f64 = t.iter().map(|v| v * v).sum();
            if !total.is_finite() {
                return Err(perr(format!("non-finite output (m {m}, ear {ear})")));
            }
            // Shortest prefix (>= n) whose remaining tail is <= TAIL_DB of this IR,
            // searched in the first half; the rest must be negligible (no wrap).
            let thr = total * 10f64.powf(TAIL_DB / 10.0);
            let mut tail = 0.0f64;
            let mut k_ir = n;
            for i in (0..nf).rev() {
                tail += t[i] * t[i];
                if tail > thr {
                    k_ir = (i + 1).max(n);
                    break;
                }
            }
            if k_ir > half {
                return Err(perr(format!(
                    "IR m {m} ear {ear} does not decay within {half} samples: {:?}",
                    (0..8)
                        .map(|j| (10.0
                            * (t[j * nf / 8..(j + 1) * nf / 8]
                                .iter()
                                .map(|v| v * v)
                                .sum::<f64>()
                                / total)
                                .log10()) as i32)
                        .collect::<Vec<_>>()
                )));
            }
            keep = keep.max(k_ir);
            let beyond: f64 = t[half..].iter().map(|v| v * v).sum();
            outs.push((t[..half].to_vec(), beyond));
        }
    }
    let mut worst = 0.0f64;
    let mut irs: Vec<[Vec<f64>; 2]> = Vec::with_capacity(set.len());
    let mut it = outs.into_iter();
    for _ in 0..set.len() {
        let mut pair: [Vec<f64>; 2] = [Vec::new(), Vec::new()];
        for x in pair.iter_mut() {
            let (mut v, beyond) = it.next().ok_or_else(|| perr("internal count"))?;
            v.resize(keep.max(v.len()), 0.0);
            let total: f64 = v.iter().map(|a| a * a).sum::<f64>() + beyond;
            let lost: f64 = v[keep..].iter().map(|a| a * a).sum::<f64>() + beyond;
            if total > 0.0 {
                worst = worst.max(lost / total);
            }
            v.truncate(keep);
            *x = v;
        }
        irs.push(pair);
    }
    let worst_db = 10.0 * worst.max(1e-300).log10();
    if worst_db > TAIL_DB {
        return Err(perr(format!(
            "tail energy lost {worst_db:.1} dB exceeds {TAIL_DB} dB"
        )));
    }
    let out = HrirSet::from_parts(&set.name, fs, set.positions().to_vec(), &irs)?;
    Ok((
        out,
        PinnaReport {
            params: *p,
            applied: true,
            from_len: n,
            to_len: keep,
            worst_tail_db: worst_db,
            ms: t0.elapsed().as_secs_f64() * 1e3,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::energy_gain;

    /// The Newton energy step errors instead of returning an unconverged gain.
    #[test]
    fn energy_gain_errors_when_unsolvable() {
        // Solvable: 0.5 + 0.5 e^{2c} = 2 -> c = ln(3)/2.
        let c = energy_gain(0.5, &[(0.5, 1.0)], 2.0).unwrap();
        assert!((c - 3f64.ln() / 2.0).abs() < 1e-9);
        // Target below the fixed part: no c exists.
        let e = energy_gain(2.0, &[(0.5, 1.0)], 1.0).unwrap_err();
        assert!(e.contains("residual"), "{e}");
        // No adjustable bins (df = 0) and a mismatch.
        assert!(energy_gain(1.0, &[], 2.0).is_err());
        // Non-finite input.
        assert!(energy_gain(f64::NAN, &[(0.5, 1.0)], 1.0).is_err());
    }
}
