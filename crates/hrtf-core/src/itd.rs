//! Setup-time ITD scaling (`itd_scale`, head size; D-160..D-162; DESIGN-personalise aspect 1).
//! Never called on the audio thread.
//!
//! Per direction `m` the interaural delay `tau` (R re L, samples) is measured as the peak
//! of the cross-correlation of the two ears restricted to [`ITD_BAND_HZ`] (300-1400 Hz):
//! the low-frequency ITD, which dominates lateralisation of broadband sounds, and the same
//! band the verification measures. Onset ITD was rejected: a threshold onset of the quiet
//! shadowed ear is noise-sensitive and differs from the LF ITD (the ear's dominant cue).
//! The peak is found on a 1-sample grid over +-1 ms, then refined by Newton steps on the
//! exact band-limited correlation (sub-sample, analytic in the cross-spectrum).
//!
//! New ITD = `s tau`. The change `(s - 1) tau` is applied as the brief's opposite shifts of
//! +-(s - 1) tau / 2 PLUS a per-direction common delay of (s - 1)|tau| / 2, i.e. only the
//! LATER (far, shadowed) ear moves, by `(s - 1)|tau|`; the first-arriving ear is untouched.
//! Why: with a pure +-split, s > 1 would move the lateral near ear (the set's earliest
//! onset) earlier and the common lead trim would shrink (every other direction, incl. the
//! median plane, gets later: added latency); s < 1 would move the median plane. Anchoring
//! the first arrival keeps the lead trim, every onset that defines latency, and the median
//! plane (tau ~ 0) exactly as measured. Only the absolute arrival of the far ear differs.
//!
//! Shift: integer shift + Thiran allpass fractional delay of order [`THIRAN_ORDER`]
//! (delay in [N - 0.5, N + 0.5), maximally flat group delay at DC). |H| = 1 exactly, so
//! spectrum and ILD are unchanged at every frequency; the delay is exact at low
//! frequencies (the ITD band) and drifts by a fraction of a sample towards Nyquist. It is
//! CAUSAL: no pre-ringing. A linear-phase windowed sinc was tried first and rejected:
//! on full-band onsets (directions near the median plane, where the far ear is not
//! shadowed) its symmetric Nyquist ringing put up to -50.7 dB (re the louder ear) before
//! the shifted -60 dB lead point at s = 0.7 (KEMAR az 174 el -40), i.e. pre-ringing worse
//! than the lead-trim criterion. Integer shifts (incl. 0) are exact copies. The result is
//! computed [`TAIL_EXTRA`] samples past the end (the allpass tail must have decayed below
//! [`crate::pinna::TAIL_DB`] there, else error), then the common output is cut only where
//! every IR's remaining tail is <= TAIL_DB of its own energy. Samples that would land
//! before index 0 (an advance, s < 1, of the far ear's pre-arrival measurement noise) are
//! dropped and reported; that loss must stay below the lead-trim criterion
//! ([`crate::TRIM_THRESH_DB`] re the louder ear), else the call fails.
//!
//! `s = 1` is the identity and is never computed: the caller skips the transform.

use crate::sofa::{HrirSet, SofaError};
use realfft::RealFftPlanner;

/// Allowed `itd_scale` range.
pub const ITD_SCALE_RANGE: (f64, f64) = (0.7, 1.3);
/// Band of the ITD estimate (Hz).
pub const ITD_BAND_HZ: (f64, f64) = (300.0, 1400.0);
/// Post-transform ITD check: relative tolerance ...
pub const ITD_TOL_REL: f64 = 0.03;
/// ... or this absolute one (us), whichever is larger.
pub const ITD_TOL_US: f64 = 5.0;
/// Largest |ITD| searched (s).
pub const ITD_MAX_S: f64 = 1.0e-3;
/// Order of the Thiran allpass fractional delay.
pub const THIRAN_ORDER: usize = 4;
/// Samples computed past the input's end before the common tail cut (the allpass tail
/// decays far below TAIL_DB within this; checked).
pub const TAIL_EXTRA: usize = 64;

/// What the transform did, for logging and evidence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItdReport {
    pub scale: f64,
    /// False when skipped (identity).
    pub applied: bool,
    pub from_len: usize,
    pub to_len: usize,
    /// Largest measured |ITD| of the input set, microseconds.
    pub max_itd_us: f64,
    /// Largest shift applied to a far ear, samples (signed: < 0 = advance).
    pub max_shift: f64,
    /// Worst energy dropped before index 0 (advances), dB re the louder ear of that
    /// direction (must be <= TRIM_THRESH_DB; -inf when nothing was dropped).
    pub worst_head_db: f64,
    /// Worst energy dropped by the output cut, dB re the IR's own energy (<= TAIL_DB).
    pub worst_tail_db: f64,
    /// Worst |re-measured ITD - s x original| over all directions, us (checked).
    pub worst_itd_err_us: f64,
    /// Wall time of the transform, ms.
    pub ms: f64,
}

impl ItdReport {
    pub fn identity(len: usize) -> Self {
        ItdReport {
            scale: 1.0,
            applied: false,
            from_len: len,
            to_len: len,
            max_itd_us: 0.0,
            max_shift: 0.0,
            worst_head_db: f64::NEG_INFINITY,
            worst_tail_db: f64::NEG_INFINITY,
            worst_itd_err_us: 0.0,
            ms: 0.0,
        }
    }
}

fn ierr(s: impl std::fmt::Display) -> SofaError {
    SofaError::Processing(format!("itd: {s}"))
}

/// Loud range check; the message names the allowed range.
pub fn validate_scale(s: f64) -> Result<(), String> {
    let (lo, hi) = ITD_SCALE_RANGE;
    if !(s.is_finite() && (lo..=hi).contains(&s)) {
        return Err(format!(
            "itd_scale {s} out of range: allowed {lo}..={hi} (1.0 = measured head, default; >1 = larger head)"
        ));
    }
    Ok(())
}

/// Band-limited cross-correlation ITD estimator, reusable for many pairs of one length.
pub struct ItdMeter {
    nf: usize,
    fwd: std::sync::Arc<dyn realfft::RealToComplex<f64>>,
    k_lo: usize,
    k_hi: usize,
    max_lag: f64,
    t: Vec<f64>,
    l: Vec<num_complex::Complex<f64>>,
    r: Vec<num_complex::Complex<f64>>,
    x: Vec<num_complex::Complex<f64>>,
    c: Vec<f64>,
}

impl ItdMeter {
    /// Meter for IRs of at most `len` samples at `fs`.
    pub fn new(len: usize, fs: f64) -> Self {
        let nf = (4 * len).next_power_of_two().max(1024);
        let fwd = RealFftPlanner::<f64>::new().plan_fft_forward(nf);
        let bin = fs / nf as f64;
        let k_lo = (ITD_BAND_HZ.0 / bin).ceil() as usize;
        let k_hi = ((ITD_BAND_HZ.1 / bin).floor() as usize).min(nf / 2);
        ItdMeter {
            nf,
            t: fwd.make_input_vec(),
            l: fwd.make_output_vec(),
            r: fwd.make_output_vec(),
            x: Vec::with_capacity(k_hi + 1 - k_lo),
            c: Vec::new(),
            fwd,
            k_lo,
            k_hi,
            max_lag: (ITD_MAX_S * fs).ceil(),
        }
    }

    /// ITD of the pair, samples: the lag of R re L at the peak of their 300-1400 Hz
    /// cross-correlation (> 0: R later, the source is on the left).
    pub fn itd(&mut self, left: &[f64], right: &[f64]) -> f64 {
        assert!(left.len() * 2 <= self.nf && right.len() * 2 <= self.nf);
        for (src, dst) in [(left, 0usize), (right, 1)] {
            self.t.fill(0.0);
            self.t[..src.len()].copy_from_slice(src);
            let out = if dst == 0 { &mut self.l } else { &mut self.r };
            // Lengths are fixed by construction; the FFT cannot fail.
            self.fwd.process(&mut self.t, out).expect("fft");
        }
        self.x.clear();
        for k in self.k_lo..=self.k_hi {
            self.x.push(self.l[k].conj() * self.r[k]);
        }
        let w0 = 2.0 * std::f64::consts::PI / self.nf as f64;
        let (k_lo, x) = (self.k_lo, &self.x[..]);
        // c(tau) = sum Re(X_k e^{j w_k tau}) and its first two derivatives.
        let eval = |tau: f64| -> (f64, f64, f64) {
            let (mut c, mut d1, mut d2) = (0.0, 0.0, 0.0);
            for (i, xk) in x.iter().enumerate() {
                let w = w0 * (k_lo + i) as f64;
                let (sn, cs) = (w * tau).sin_cos();
                let re = xk.re * cs - xk.im * sn;
                let im = xk.re * sn + xk.im * cs;
                c += re;
                d1 -= w * im;
                d2 -= w * w * re;
            }
            (c, d1, d2)
        };
        // Coarse grid (integer lags): c[lag] by per-bin phasor rotation (no sin/cos per lag).
        let ml = self.max_lag as i64;
        self.c.clear();
        self.c.resize((2 * ml + 1) as usize, 0.0);
        for (i, xk) in x.iter().enumerate() {
            let w = w0 * (k_lo + i) as f64;
            let rot = num_complex::Complex::from_polar(1.0, w);
            let mut z = xk * num_complex::Complex::from_polar(1.0, -w * ml as f64);
            for c in self.c.iter_mut() {
                *c += z.re;
                z *= rot;
            }
        }
        let mut best = (0.0f64, f64::NEG_INFINITY);
        for (i, &c) in self.c.iter().enumerate() {
            if c > best.1 {
                best = ((i as i64 - ml) as f64, c);
            }
        }
        let mut tau = best.0;
        for _ in 0..30 {
            let (_, d1, d2) = eval(tau);
            if d2.is_nan() || d2 >= 0.0 {
                break;
            }
            let step = (-d1 / d2).clamp(-0.5, 0.5);
            tau += step;
            if step.abs() < 1e-9 {
                break;
            }
        }
        tau
    }
}

/// Thiran allpass coefficients `a[0..=N]` (a[0] = 1) for a delay of `d` samples,
/// d in [N - 0.5, N + 0.5) (stable, maximally flat group delay at DC).
fn thiran(d: f64) -> [f64; THIRAN_ORDER + 1] {
    let n = THIRAN_ORDER;
    let mut a = [0.0f64; THIRAN_ORDER + 1];
    for (k, ak) in a.iter_mut().enumerate() {
        // (-1)^k C(N, k) prod_{i=0..N} (d - N + i) / (d - N + k + i)
        let mut binom = 1.0f64;
        for j in 0..k {
            binom = binom * (n - j) as f64 / (j + 1) as f64;
        }
        let mut prod = 1.0f64;
        for i in 0..=n {
            prod *= (d - n as f64 + i as f64) / (d - n as f64 + k as f64 + i as f64);
        }
        *ak = if k % 2 == 0 { binom } else { -binom } * prod;
    }
    a
}

/// Delay `x` by `delta` samples (any sign) into `y` (index 0 = x's index 0); returns the
/// energy that fell before index 0 and the energy left past the end of `y` (must be
/// negligible). Integer delays are exact copies; otherwise an integer shift plus a
/// Thiran allpass of delay in [N - 0.5, N + 0.5): causal (no pre-ringing), |H| = 1.
fn shift_into(x: &[f64], delta: f64, y: &mut [f64]) -> (f64, f64) {
    let mut head = 0.0f64;
    let mut beyond = 0.0f64;
    let mut put = |i: i64, v: f64, y: &mut [f64]| {
        if i < 0 {
            head += v * v;
        } else if (i as usize) < y.len() {
            y[i as usize] += v;
        } else {
            beyond += v * v;
        }
    };
    let n = THIRAN_ORDER as i64;
    if delta == delta.round() {
        for (j, &v) in x.iter().enumerate() {
            put(j as i64 + delta as i64, v, y);
        }
    } else {
        let k = delta.round() as i64 - n;
        let a = thiran(delta - k as f64);
        // Direct form I: w[t] = sum_j a[N-j] x[t-j] - sum_{j>=1} a[j] w[t-j]; y[t + k] = w[t].
        let total = (y.len() as i64 - k).max(0) as usize + TAIL_EXTRA;
        let mut wh = [0.0f64; THIRAN_ORDER + 1];
        for t in 0..total {
            let mut acc = 0.0f64;
            for j in 0..=THIRAN_ORDER {
                if t >= j && t - j < x.len() {
                    acc += a[THIRAN_ORDER - j] * x[t - j];
                }
            }
            for j in 1..=THIRAN_ORDER {
                acc -= a[j] * wh[j - 1];
            }
            wh.copy_within(0..THIRAN_ORDER, 1);
            wh[0] = acc;
            put(t as i64 + k, acc, y);
        }
    }
    (head, beyond)
}

/// Scale the ITD of every direction of `set` (any rate) by `s` (see the module doc).
/// `s == 1` returns a clone and an identity report without computing anything.
pub fn scale_itd(set: &HrirSet, s: f64) -> Result<(HrirSet, ItdReport), SofaError> {
    validate_scale(s).map_err(ierr)?;
    let n = set.ir_len();
    if s == 1.0 {
        return Ok((set.clone(), ItdReport::identity(n)));
    }
    let t0 = std::time::Instant::now();
    let fs = set.sample_rate();
    let mut meter = ItdMeter::new(n, fs);
    let taus: Vec<f64> = (0..set.len())
        .map(|m| meter.itd(set.ir(m, 0), set.ir(m, 1)))
        .collect();
    let max_tau = taus.iter().fold(0.0f64, |a, t| a.max(t.abs()));
    let max_pos = taus
        .iter()
        .map(|t| (s - 1.0) * t.abs())
        .fold(0.0f64, f64::max);
    let ext = max_pos.ceil() as usize + TAIL_EXTRA;
    let out_len = n + ext;
    let energy = |x: &[f64]| x.iter().map(|v| v * v).sum::<f64>();
    let mut irs: Vec<[Vec<f64>; 2]> = Vec::with_capacity(set.len());
    let (mut worst_head, mut max_shift) = (0.0f64, 0.0f64);
    for (m, &tau) in taus.iter().enumerate() {
        let delta = (s - 1.0) * tau.abs();
        // Far (later) ear: R when tau > 0. tau == 0 exactly: nothing moves.
        let far = if tau > 0.0 { 1 } else { 0 };
        let ep = energy(set.ir(m, 0)).max(energy(set.ir(m, 1)));
        let mut pair: [Vec<f64>; 2] = [vec![0.0; out_len], vec![0.0; out_len]];
        for (ear, y) in pair.iter_mut().enumerate() {
            let x = set.ir(m, ear);
            if ear == far && delta != 0.0 {
                let (head, beyond) = shift_into(x, delta, y);
                let own = energy(x);
                if beyond.is_nan() || beyond > own * 10f64.powf(crate::pinna::TAIL_DB / 10.0) {
                    return Err(ierr(format!(
                        "allpass tail does not decay within {TAIL_EXTRA} samples (m {m})"
                    )));
                }
                if ep > 0.0 {
                    worst_head = worst_head.max(head / ep);
                }
                if delta.abs() > max_shift.abs() {
                    max_shift = delta;
                }
            } else {
                y[..n].copy_from_slice(x);
            }
            if !y.iter().all(|v| v.is_finite()) {
                return Err(ierr(format!("non-finite output (m {m}, ear {ear})")));
            }
        }
        irs.push(pair);
    }
    let worst_head_db = 10.0 * worst_head.max(1e-300).log10();
    if worst_head_db > crate::TRIM_THRESH_DB {
        return Err(ierr(format!(
            "advance drops {worst_head_db:.1} dB re the louder ear (> lead-trim criterion {} dB)",
            crate::TRIM_THRESH_DB
        )));
    }
    // Common cut: shortest length >= n whose dropped tail is <= TAIL_DB of every IR.
    let tail_lin = 10f64.powf(crate::pinna::TAIL_DB / 10.0);
    let mut keep = n;
    for pair in &irs {
        for y in pair {
            let total = energy(y);
            let mut tail = 0.0f64;
            for i in (0..out_len).rev() {
                tail += y[i] * y[i];
                if tail > total * tail_lin {
                    keep = keep.max(i + 1);
                    break;
                }
            }
        }
    }
    let mut worst_tail = 0.0f64;
    for pair in irs.iter_mut() {
        for y in pair.iter_mut() {
            let total = energy(y);
            if total > 0.0 {
                worst_tail = worst_tail.max(energy(&y[keep..]) / total);
            }
            y.truncate(keep);
        }
    }
    let out = HrirSet::from_parts(&set.name, fs, set.positions().to_vec(), &irs)?;
    // Verify: the re-measured ITD must be s x the original within max(3 %, 5 us) at every
    // direction (short or atypical IRs can break the pure-delay assumption: error, not silent).
    let mut meter2 = ItdMeter::new(keep, fs);
    let tol_abs = ITD_TOL_US * 1e-6 * fs;
    let mut worst_err_us = 0.0f64;
    for (m, &tau) in taus.iter().enumerate() {
        let want = s * tau;
        let got = meter2.itd(out.ir(m, 0), out.ir(m, 1));
        let err = (got - want).abs();
        worst_err_us = worst_err_us.max(err / fs * 1e6);
        if err > (ITD_TOL_REL * want.abs()).max(tol_abs) {
            return Err(ierr(format!(
                "ITD check failed at m {m}: {:.1} us, want {:.1} us (s {s} x {:.1} us; tolerance max({:.0} %, {ITD_TOL_US} us))",
                got / fs * 1e6,
                want / fs * 1e6,
                tau / fs * 1e6,
                ITD_TOL_REL * 100.0
            )));
        }
    }
    Ok((
        out,
        ItdReport {
            scale: s,
            applied: true,
            from_len: n,
            to_len: keep,
            max_itd_us: max_tau / fs * 1e6,
            max_shift,
            worst_head_db,
            worst_tail_db: 10.0 * worst_tail.max(1e-300).log10(),
            worst_itd_err_us: worst_err_us,
            ms: t0.elapsed().as_secs_f64() * 1e3,
        },
    ))
}
