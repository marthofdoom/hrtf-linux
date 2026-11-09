//! HRIR set loading (setup time only; never called on the audio thread).
//!
//! D-005 (closed 2026-11-02): SOFA files are converted ONCE by `tools/sofa2hrir.py`
//! (h5py) into a trivial little-endian `.hrir` file that this module reads with no
//! dependencies. The original SOFA stays in `data/hrtf/`. Format (all little-endian,
//! no padding):
//!
//! ```text
//! magic      8 bytes  b"HRIRF64\0"
//! version    u32      = 1
//! M          u32      measurements
//! R          u32      receivers (= 2; 0 = left ear, 1 = right ear)
//! N          u32      IR length in samples (SOFA Data.Delay already applied as leading zeros)
//! fs         f64      sample rate (Hz)
//! name_len   u32, then name_len bytes UTF-8 (database / listener name)
//! positions  f64[M][3]  azimuth deg (CCW from front, +90 = left), elevation deg (up +), distance m
//! ir         f64[M][R][N]
//! ```
//!
//! IRs are kept in f64 through setup (resampling, lead trim, partition FFTs) and only
//! become f32 as frequency-domain filter partitions. ITD is preserved: no minimum-phase
//! conversion of the HRIRs, no per-IR onset alignment, no truncation of the tail. The only
//! samples ever removed are the common pre-onset lead (`trim_common_lead`, <= -60 dB).

use realfft::RealFftPlanner;
use std::fmt;
use std::path::Path;

const MAGIC: &[u8; 8] = b"HRIRF64\0";

#[derive(Debug)]
pub enum SofaError {
    Io(std::io::Error),
    /// The file is not a valid `.hrir` (or the in-memory set is malformed).
    Format(String),
    /// A setup-time DSP step (resample, EQ design, FFT) failed or was given bad parameters.
    Processing(String),
}

impl fmt::Display for SofaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SofaError::Io(e) => write!(f, "HRIR file I/O error: {e}"),
            SofaError::Format(s) => write!(f, "HRIR file format error: {s}"),
            SofaError::Processing(s) => write!(f, "HRIR processing error: {s}"),
        }
    }
}

impl std::error::Error for SofaError {}

impl From<std::io::Error> for SofaError {
    fn from(e: std::io::Error) -> Self {
        SofaError::Io(e)
    }
}

/// Source position in SOFA spherical convention.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourcePos {
    /// Degrees, counter-clockwise from front: +90 = left, -90 (= 270) = right.
    pub azimuth_deg: f64,
    /// Degrees, +90 = above.
    pub elevation_deg: f64,
    pub distance_m: f64,
}

impl SourcePos {
    /// Unit direction vector (x front, y left, z up).
    pub fn unit(&self) -> [f64; 3] {
        let (az, el) = (
            self.azimuth_deg.to_radians(),
            self.elevation_deg.to_radians(),
        );
        [el.cos() * az.cos(), el.cos() * az.sin(), el.sin()]
    }
}

/// A set of HRIR pairs, f64, at one sample rate.
#[derive(Debug, Clone)]
pub struct HrirSet {
    pub name: String,
    sample_rate: f64,
    ir_len: usize,
    positions: Vec<SourcePos>,
    /// `[m][ear][n]` flattened.
    ir: Vec<f64>,
}

/// What `trim_common_lead` did, for logging/evidence.
#[derive(Debug, Clone, Copy)]
pub struct TrimReport {
    /// Samples dropped from the start of every IR (= `lead_pair - guard`).
    pub dropped: usize,
    pub guard: usize,
    /// Largest common lead within the threshold, louder-ear reference.
    pub lead_pair: usize,
    /// Same with each IR's own energy as reference (reported only).
    pub lead_strict: usize,
    /// Worst dropped energy, dB re the measurement's louder ear (<= threshold).
    pub worst_pair_db: f64,
    /// Worst dropped energy, dB re the IR's own energy.
    pub worst_ir_db: f64,
    /// `dropped` in milliseconds at the set's rate (latency removed).
    pub ms: f64,
}

/// What `resampled` did, for logging/evidence.
#[derive(Debug, Clone, Copy)]
pub struct ResampleReport {
    pub from_rate: f64,
    pub to_rate: f64,
    pub from_len: usize,
    pub to_len: usize,
    /// Largest (over all IRs) fraction of interpolated energy falling outside the kept
    /// `to_len` samples (the negative-time pre-ring of band-limited interpolation), in dB.
    /// -inf if no resampling.
    pub worst_spill_db: f64,
}

impl HrirSet {
    /// Load a `.hrir` file (see module docs). A `.sofa` path is rejected with instructions.
    pub fn load(path: &Path) -> Result<Self, SofaError> {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sofa"))
        {
            return Err(SofaError::Format(format!(
                "{} is a SOFA file; convert it once with `tools/sofa2hrir.py in.sofa out.hrir` (D-005)",
                path.display()
            )));
        }
        let bytes = std::fs::read(path)?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self, SofaError> {
        let mut r = Reader { b, pos: 0 };
        if r.take(8)? != MAGIC {
            return Err(SofaError::Format("bad magic (not an HRIRF64 file)".into()));
        }
        let version = r.u32()?;
        if version != 1 {
            return Err(SofaError::Format(format!("unsupported version {version}")));
        }
        let m = r.u32()? as usize;
        let rcv = r.u32()? as usize;
        let n = r.u32()? as usize;
        let fs = r.f64()?;
        if rcv != 2 {
            return Err(SofaError::Format(format!(
                "need 2 receivers, file has {rcv}"
            )));
        }
        if m == 0 || n == 0 || !(fs.is_finite() && fs > 0.0) {
            return Err(SofaError::Format(format!(
                "degenerate header M={m} N={n} fs={fs}"
            )));
        }
        let name_len = r.u32()? as usize;
        let name = String::from_utf8_lossy(r.take(name_len)?).into_owned();
        // Checked sizes (L2): a corrupt header must be an error, never an overflow panic
        // or an attempt to allocate more than the file holds.
        let too_big = || SofaError::Format(format!("header sizes overflow (M={m}, N={n})"));
        let pos_bytes = m.checked_mul(3 * 8).ok_or_else(too_big)?;
        let count = m
            .checked_mul(2)
            .and_then(|v| v.checked_mul(n))
            .ok_or_else(too_big)?;
        let ir_bytes = count.checked_mul(8).ok_or_else(too_big)?;
        let need = pos_bytes.checked_add(ir_bytes).ok_or_else(too_big)?;
        if need != b.len() - r.pos {
            return Err(SofaError::Format(format!(
                "file size mismatch: header needs {need} bytes after the name, file has {}",
                b.len() - r.pos
            )));
        }
        let mut positions = Vec::with_capacity(m);
        for _ in 0..m {
            let p = SourcePos {
                azimuth_deg: r.f64()?,
                elevation_deg: r.f64()?,
                distance_m: r.f64()?,
            };
            positions.push(p);
        }
        let raw = r.take(ir_bytes)?;
        let ir: Vec<f64> = raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| f64::from_le_bytes(*c))
            .collect();
        if r.pos != b.len() {
            return Err(SofaError::Format(format!(
                "{} trailing bytes after IR data",
                b.len() - r.pos
            )));
        }
        if ir.iter().any(|v| !v.is_finite()) {
            return Err(SofaError::Format("non-finite IR sample".into()));
        }
        Ok(HrirSet {
            name,
            sample_rate: fs,
            ir_len: n,
            positions,
            ir,
        })
    }

    /// Build directly (used by tests and synthetic sets). `irs[m] = [left, right]`.
    pub fn from_parts(
        name: &str,
        sample_rate: f64,
        positions: Vec<SourcePos>,
        irs: &[[Vec<f64>; 2]],
    ) -> Result<Self, SofaError> {
        let n = irs.first().map(|p| p[0].len()).unwrap_or(0);
        if positions.len() != irs.len() || n == 0 {
            return Err(SofaError::Format("from_parts: shape mismatch".into()));
        }
        let mut ir = Vec::with_capacity(irs.len() * 2 * n);
        for pair in irs {
            for ear in pair {
                if ear.len() != n {
                    return Err(SofaError::Format("from_parts: ragged IRs".into()));
                }
                ir.extend_from_slice(ear);
            }
        }
        Ok(HrirSet {
            name: name.into(),
            sample_rate,
            ir_len: n,
            positions,
            ir,
        })
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }
    pub fn ir_len(&self) -> usize {
        self.ir_len
    }
    pub fn positions(&self) -> &[SourcePos] {
        &self.positions
    }
    pub fn len(&self) -> usize {
        self.positions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// IR of measurement `m`, `ear` 0 = left, 1 = right.
    pub fn ir(&self, m: usize, ear: usize) -> &[f64] {
        let off = (m * 2 + ear) * self.ir_len;
        &self.ir[off..off + self.ir_len]
    }

    /// Index of the measurement nearest (great-circle) to the given direction.
    pub fn nearest(&self, azimuth_deg: f64, elevation_deg: f64) -> usize {
        let t = SourcePos {
            azimuth_deg,
            elevation_deg,
            distance_m: 1.0,
        }
        .unit();
        let mut best = (0usize, f64::NEG_INFINITY);
        for (i, p) in self.positions.iter().enumerate() {
            let u = p.unit();
            let dot = u[0] * t[0] + u[1] * t[1] + u[2] * t[2];
            if dot > best.1 {
                best = (i, dot);
            }
        }
        best.0
    }

    /// Remove the common leading delay of the set (L6, D-020): the largest `N` such that
    /// dropping the first `N` samples of EVERY IR removes at most `thresh_db` of the
    /// energy of that measurement, minus a `guard` of samples. The same number is dropped
    /// from every IR, so all relative timing (ITD, onset differences between directions)
    /// is untouched; only the absolute onset (latency) shrinks.
    ///
    /// Energy reference: the LOUDER ear of the same measurement (both ears of a direction
    /// are heard together). Measured against each IR's own energy instead ("strict"), a
    /// few quiet contralateral MIT KEMAR IRs limit N to 5 samples at 44.1 kHz: their
    /// pre-arrival samples are 16-bit measurement noise / DC offset (1-4 LSB) at -59 dB of
    /// their own (-15 dB) energy. `TrimReport` gives both figures.
    pub fn trim_common_lead(&mut self, thresh_db: f64, guard: usize) -> TrimReport {
        let thr = 10f64.powf(thresh_db / 10.0);
        let n = self.ir_len;
        // Largest prefix length whose energy <= limit.
        let lead = |x: &[f64], limit: f64| -> usize {
            let mut acc = 0.0f64;
            for (i, v) in x.iter().enumerate() {
                acc += v * v;
                if acc > limit {
                    return i;
                }
            }
            x.len()
        };
        let energy = |x: &[f64]| x.iter().map(|v| v * v).sum::<f64>();
        let (mut lead_pair, mut lead_strict) = (n, n);
        for m in 0..self.len() {
            let e = [energy(self.ir(m, 0)), energy(self.ir(m, 1))];
            let ep = e[0].max(e[1]);
            for (ear, &ee) in e.iter().enumerate() {
                let x = self.ir(m, ear);
                lead_pair = lead_pair.min(lead(x, thr * ep));
                lead_strict = lead_strict.min(lead(x, thr * ee));
            }
        }
        // Never drop the whole IR.
        let drop = lead_pair.saturating_sub(guard).min(n.saturating_sub(1));
        let (mut worst_pair, mut worst_ir) = (0.0f64, 0.0f64);
        for m in 0..self.len() {
            let e = [energy(self.ir(m, 0)), energy(self.ir(m, 1))];
            let ep = e[0].max(e[1]);
            for (ear, &ee) in e.iter().enumerate() {
                let d = energy(&self.ir(m, ear)[..drop]);
                if ep > 0.0 {
                    worst_pair = worst_pair.max(d / ep);
                }
                if ee > 0.0 {
                    worst_ir = worst_ir.max(d / ee);
                }
            }
        }
        if drop > 0 {
            let nn = n - drop;
            let mut out = Vec::with_capacity(self.len() * 2 * nn);
            for m in 0..self.len() {
                for ear in 0..2 {
                    out.extend_from_slice(&self.ir(m, ear)[drop..]);
                }
            }
            self.ir = out;
            self.ir_len = nn;
        }
        let db = |x: f64| 10.0 * x.max(1e-300).log10();
        TrimReport {
            dropped: drop,
            guard,
            lead_pair,
            lead_strict,
            worst_pair_db: db(worst_pair),
            worst_ir_db: db(worst_ir),
            ms: drop as f64 / self.sample_rate * 1e3,
        }
    }

    /// Resample every IR once to `to_rate` (setup time). Exact band-limited (DFT)
    /// interpolation in f64: the IR is zero-padded to >= 2N, transformed with a length
    /// that is an integer multiple of the reduced rate ratio, the spectrum is copied
    /// (upsampling: zero-extended; downsampling: brick-wall at the new Nyquist), and
    /// inverse-transformed. Amplitudes are scaled by from/to so the *frequency response*
    /// (not the sample values) is preserved. Rates must be integral Hz.
    ///
    /// Output length: NOT ceil(N * to/from). Measured IR sets are often cut off hard at
    /// N (MIT KEMAR: up to -25 dB of an IR's energy in its last 32 samples), so the exact
    /// band-limited interpolant rings on past the end; cutting at ceil(N*to/from) drops up
    /// to -47.6 dB of energy (KEMAR 44.1->48 k). We keep the whole causal half of the
    /// transform period after the IR (`n2 + (l2 - n2) / 2`, 839 samples for KEMAR at 48 k);
    /// the only part discarded is the negative-time pre-ring of the first samples
    /// (reported as `worst_spill_db`, -72 dB for KEMAR).
    pub fn resampled(&self, to_rate: f64) -> Result<(HrirSet, ResampleReport), SofaError> {
        let from = self.sample_rate;
        if (from - to_rate).abs() < 1e-9 {
            let rep = ResampleReport {
                from_rate: from,
                to_rate,
                from_len: self.ir_len,
                to_len: self.ir_len,
                worst_spill_db: f64::NEG_INFINITY,
            };
            return Ok((self.clone(), rep));
        }
        if from.fract() != 0.0 || to_rate.fract() != 0.0 || to_rate <= 0.0 {
            return Err(SofaError::Processing(format!(
                "resample needs integral rates, got {from} -> {to_rate}"
            )));
        }
        let (fi, ti) = (from as u64, to_rate as u64);
        let g = gcd(fi, ti);
        let (q, p) = ((fi / g) as usize, (ti / g) as usize); // to/from = p/q
        let n = self.ir_len;
        let k = (2 * n).div_ceil(q).max(1);
        let (l1, l2) = (q * k, p * k);
        let n2 = (n * p).div_ceil(q);
        let n2 = n2 + (l2.saturating_sub(n2)) / 2;
        if n2 > l2 {
            return Err(SofaError::Processing(
                "resample: internal length error".into(),
            ));
        }
        let mut planner = RealFftPlanner::<f64>::new();
        let f1 = planner.plan_fft_forward(l1);
        let i2 = planner.plan_fft_inverse(l2);
        let mut tin = f1.make_input_vec();
        let mut spec1 = f1.make_output_vec();
        let mut spec2 = i2.make_input_vec();
        let mut tout = i2.make_output_vec();
        // Inverse is unnormalised: x2 = irfft(Y)/l2 ; x = irfft(X)/l1.
        // Value-preserving: Y = X * l2/l1. Response-preserving: additionally * from/to.
        let scale = (l2 as f64 / l1 as f64) * (from / to_rate) / l2 as f64;
        let mut out = Vec::with_capacity(self.len() * 2 * n2);
        let mut worst_spill = 0.0f64;
        for m in 0..self.len() {
            for ear in 0..2 {
                tin.iter_mut().for_each(|v| *v = 0.0);
                tin[..n].copy_from_slice(self.ir(m, ear));
                f1.process(&mut tin, &mut spec1)
                    .map_err(|e| SofaError::Processing(format!("fft: {e}")))?;
                spec2
                    .iter_mut()
                    .for_each(|c| *c = num_complex::Complex::new(0.0, 0.0));
                let (h1, h2) = (l1 / 2, l2 / 2);
                if l2 > l1 {
                    spec2[..=h1].copy_from_slice(&spec1[..=h1]);
                    if l1 % 2 == 0 {
                        // Old Nyquist bin represented +f and -f together; split it.
                        spec2[h1] *= 0.5;
                    }
                } else {
                    spec2[..=h2].copy_from_slice(&spec1[..=h2]);
                }
                spec2[0].im = 0.0;
                if l2 % 2 == 0 {
                    spec2[h2].im = 0.0;
                }
                i2.process(&mut spec2, &mut tout)
                    .map_err(|e| SofaError::Processing(format!("ifft: {e}")))?;
                let total: f64 = tout.iter().map(|v| v * v).sum();
                let kept: f64 = tout[..n2].iter().map(|v| v * v).sum();
                if total > 0.0 {
                    worst_spill = worst_spill.max((total - kept).max(0.0) / total);
                }
                out.extend(tout[..n2].iter().map(|v| v * scale));
            }
        }
        let rep = ResampleReport {
            from_rate: from,
            to_rate,
            from_len: n,
            to_len: n2,
            worst_spill_db: 10.0 * worst_spill.max(1e-300).log10(),
        };
        Ok((
            HrirSet {
                name: self.name.clone(),
                sample_rate: to_rate,
                ir_len: n2,
                positions: self.positions.clone(),
                ir: out,
            },
            rep,
        ))
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SofaError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len());
        match end {
            Some(e) => {
                let s = &self.b[self.pos..e];
                self.pos = e;
                Ok(s)
            }
            None => Err(SofaError::Format("truncated file".into())),
        }
    }
    fn u32(&mut self) -> Result<u32, SofaError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f64(&mut self) -> Result<f64, SofaError> {
        let s = self.take(8)?;
        Ok(f64::from_le_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }
}

/// Path of the bundled default set relative to the workspace root.
pub const DEFAULT_HRIR: &str = "data/hrtf/MIT_KEMAR_normal_pinna.hrir";

#[cfg(test)]
mod tests {
    use super::*;

    /// L2: corrupt headers are errors, never overflow panics or huge allocations.
    #[test]
    fn malformed_headers_are_errors() {
        let hdr = |m: u32, n: u32, extra: usize| {
            let mut b = MAGIC.to_vec();
            for v in [1u32, m, 2, n] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&44100f64.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend(std::iter::repeat_n(0u8, extra));
            b
        };
        for (m, n, extra) in [
            (u32::MAX, u32::MAX, 0),    // M*2*N*8 overflows
            (u32::MAX, 1, 0),           // positions alone exceed the file
            (1, 4, 24 + 2 * 4 * 8 - 1), // one byte short
            (1, 4, 24 + 2 * 4 * 8 + 1), // one byte too many
        ] {
            match HrirSet::from_bytes(&hdr(m, n, extra)) {
                Err(SofaError::Format(_)) => {}
                other => panic!("M={m} N={n} extra={extra}: {other:?}"),
            }
        }
        assert!(HrirSet::from_bytes(&hdr(1, 4, 24 + 2 * 4 * 8)).is_ok());
    }

    #[test]
    fn resample_sine_is_band_limited_exact() {
        // A windowed low-frequency sine resampled 44.1k -> 48k must match the analytic
        // signal at the new rate (scaled by from/to for response preservation).
        let n = 512;
        let f = 1000.0;
        let w = |t: f64| {
            // Hann window over the support [0, n/44100) seconds, continuous.
            let x = t * 44100.0 / n as f64;
            if (0.0..=1.0).contains(&x) {
                0.5 - 0.5 * (2.0 * std::f64::consts::PI * x).cos()
            } else {
                0.0
            }
        };
        let sig = |t: f64| w(t) * (2.0 * std::f64::consts::PI * f * t).sin();
        let x: Vec<f64> = (0..n).map(|i| sig(i as f64 / 44100.0)).collect();
        let pos = vec![SourcePos {
            azimuth_deg: 0.0,
            elevation_deg: 0.0,
            distance_m: 1.0,
        }];
        let set = HrirSet::from_parts("t", 44100.0, pos, &[[x.clone(), x]]).unwrap();
        let (r, rep) = set.resampled(48000.0).unwrap();
        // ceil(512*160/147) = 558, plus half the remaining transform period.
        assert_eq!(rep.to_len, 558 + (1120 - 558) / 2);
        let s = 44100.0 / 48000.0;
        let mut err: f64 = 0.0;
        for (i, v) in r.ir(0, 0).iter().enumerate() {
            let want = s * sig(i as f64 / 48000.0);
            err = err.max((v - want).abs());
        }
        // Hann-windowed sine is not strictly band-limited; error is set by its tiny
        // out-of-band leakage, far below f32 resolution of the signal (peak ~0.92).
        assert!(err < 1e-6, "max err {err}");
    }
}
