//! Uniformly partitioned overlap-save (UPOLS) FFT convolution, N sources -> 2 ears.
//!
//! * Block size `B` (power of two), FFT size `2B`, `B + 1` complex bins.
//! * Every IR is used at full length: `P = ceil(L / B)` partitions, nothing truncated.
//! * Per block: one forward real FFT per source, the new spectrum enters that source's
//!   frequency-domain delay line (FDL), all `source x partition` products are accumulated
//!   per ear in the frequency domain, then ONE inverse FFT per ear.
//! * Algorithmic latency: 0 samples. `process()` returns, for the block it is given,
//!   exactly `y = x * h` (the output block contains the response to the input block
//!   received in the same call). Any system latency is therefore only the host's own
//!   block buffering (one quantum when B = quantum). See `tests/latency.rs`.
//! * Filter spectra are computed in f64 and stored as f32, pre-scaled by 1/(2B) so the
//!   unnormalised inverse FFT needs no extra pass.
//! * Spectra are stored split (re / im arrays, "SoA") so the complex multiply-accumulate
//!   is a plain elementwise loop over equal-length slices: it autovectorises (SSE2 by
//!   default, AVX2/FMA with `-C target-cpu=native`). Explicit AVX2/AVX-512 with runtime
//!   dispatch would replace the body of [`mac2`] only (M4; not needed for M1 budget).
//!
//! Real-time contract: after `new()` nothing here allocates, locks, logs or makes
//! syscalls. Malformed calls (wrong channel count / block length) and FFT errors never
//! panic: they zero the output and latch `fault()` for an off-thread reporter.

use num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::fmt;
use std::sync::Arc;

#[derive(Debug)]
pub enum ConvError {
    BlockSize(usize),
    NoSources,
    EmptyIr,
    /// FFT planning/processing failed at setup.
    Fft(String),
    /// Invalid configuration / parameter value.
    Params(String),
    /// HRIR set is not at the graph rate (resample at load first).
    RateMismatch {
        set: f64,
        graph: f64,
    },
    /// Setup-time HRIR computation (calibration, EQ, crossover design) failed.
    Setup(String),
}

impl fmt::Display for ConvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConvError::BlockSize(b) => write!(f, "block size {b} must be a power of two >= 16"),
            ConvError::NoSources => write!(f, "no sources"),
            ConvError::EmptyIr => write!(f, "empty impulse response"),
            ConvError::Fft(s) => write!(f, "fft setup: {s}"),
            ConvError::Params(s) => write!(f, "invalid parameters: {s}"),
            ConvError::RateMismatch { set, graph } => write!(
                f,
                "HRIR set is at {set} Hz, graph at {graph} Hz: resample at load first"
            ),
            ConvError::Setup(s) => write!(f, "setup: {s}"),
        }
    }
}
impl std::error::Error for ConvError {}

/// Split-complex spectrum of `bins` values.
#[derive(Clone, Debug)]
pub struct Spectrum {
    pub re: Vec<f32>,
    pub im: Vec<f32>,
}

impl Spectrum {
    pub fn zeros(bins: usize) -> Self {
        Spectrum {
            re: vec![0.0; bins],
            im: vec![0.0; bins],
        }
    }
    #[inline]
    pub fn clear(&mut self) {
        self.re.fill(0.0);
        self.im.fill(0.0);
    }
    #[inline]
    pub fn bins(&self) -> usize {
        self.re.len()
    }
}

/// Complex multiply-accumulate of one input spectrum against a left/right filter pair,
/// over bins `[lo, hi)`: `acc[e] += x * h[e]`.
#[inline]
pub fn mac2(acc: &mut [Spectrum; 2], x: &Spectrum, h: &[Spectrum; 2], lo: usize, hi: usize) {
    let hi = hi.min(x.bins());
    if lo >= hi {
        return;
    }
    let [al, ar] = acc;
    let [hl, hr] = h;
    mac2_kernel(
        &mut al.re[lo..hi],
        &mut al.im[lo..hi],
        &mut ar.re[lo..hi],
        &mut ar.im[lo..hi],
        &x.re[lo..hi],
        &x.im[lo..hi],
        &hl.re[lo..hi],
        &hl.im[lo..hi],
        &hr.re[lo..hi],
        &hr.im[lo..hi],
    );
}

/// The hot loop of the whole renderer.
///
/// Written as fixed-width (8) chunks so LLVM's SLP vectoriser emits packed SSE (or
/// AVX/FMA with `-C target-cpu`) without depending on loop-vectoriser runtime alias
/// checks (4 stores x 10 pointers is near its budget). `#[inline(never)]` keeps the
/// slice arguments' `noalias`. Verified on the final LTO binary (`objdump -d
/// target/release/hrtfctl`, symbol `mac2_kernel`): packed `mulps`/`addps`/`subps`.
/// Note: `--emit asm` on the rlib shows scalar code because with `lto = "fat"`
/// vectorisation only runs at link time — inspect the binary, not the rlib asm.
///
/// Explicit AVX2/FMA (or AVX-512) with runtime dispatch would replace this body (M4),
/// only if the autovectorised version misses budget.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn mac2_kernel(
    alr: &mut [f32],
    ali: &mut [f32],
    arr: &mut [f32],
    ari: &mut [f32],
    xr: &[f32],
    xi: &[f32],
    hlr: &[f32],
    hli: &[f32],
    hrr: &[f32],
    hri: &[f32],
) {
    const W: usize = 8;
    let n = alr.len();
    let (ali, arr, ari) = (&mut ali[..n], &mut arr[..n], &mut ari[..n]);
    let (xr, xi, hlr, hli, hrr, hri) = (
        &xr[..n],
        &xi[..n],
        &hlr[..n],
        &hli[..n],
        &hrr[..n],
        &hri[..n],
    );
    let m = n / W * W;
    let chunks = alr[..m]
        .as_chunks_mut::<W>()
        .0
        .iter_mut()
        .zip(ali[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(arr[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(ari[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(xr[..m].as_chunks::<W>().0.iter())
        .zip(xi[..m].as_chunks::<W>().0.iter())
        .zip(hlr[..m].as_chunks::<W>().0.iter())
        .zip(hli[..m].as_chunks::<W>().0.iter())
        .zip(hrr[..m].as_chunks::<W>().0.iter())
        .zip(hri[..m].as_chunks::<W>().0.iter());
    for (((((((((a0, a1), a2), a3), x0), x1), h0), h1), h2), h3) in chunks {
        for j in 0..W {
            let (a, b) = (x0[j], x1[j]);
            a0[j] += a * h0[j] - b * h1[j];
            a1[j] += a * h1[j] + b * h0[j];
            a2[j] += a * h2[j] - b * h3[j];
            a3[j] += a * h3[j] + b * h2[j];
        }
    }
    // Tail (B + 1 bins: at least the Nyquist bin).
    for i in m..n {
        let (a, b) = (xr[i], xi[i]);
        alr[i] += a * hlr[i] - b * hli[i];
        ali[i] += a * hli[i] + b * hlr[i];
        arr[i] += a * hrr[i] - b * hri[i];
        ari[i] += a * hri[i] + b * hrr[i];
    }
}

/// FFT plans + scratch for one block size. Owned by each engine (no sharing, no locks).
pub struct BlockFft {
    block: usize,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    tbuf: Vec<f32>,
    cbuf: Vec<Complex<f32>>,
    scratch_f: Vec<Complex<f32>>,
    scratch_i: Vec<Complex<f32>>,
}

impl BlockFft {
    pub fn new(block: usize) -> Result<Self, ConvError> {
        if !block.is_power_of_two() || block < 16 {
            return Err(ConvError::BlockSize(block));
        }
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        let scratch_f = fwd.make_scratch_vec();
        let scratch_i = inv.make_scratch_vec();
        Ok(BlockFft {
            block,
            tbuf: vec![0.0; 2 * block],
            cbuf: vec![Complex::new(0.0, 0.0); block + 1],
            fwd,
            inv,
            scratch_f,
            scratch_i,
        })
    }
    pub fn block(&self) -> usize {
        self.block
    }
    pub fn bins(&self) -> usize {
        self.block + 1
    }

    /// Spectrum of a `2B` time frame. Returns false on (impossible-by-construction) error.
    #[inline]
    pub fn forward(&mut self, frame: &[f32], out: &mut Spectrum) -> bool {
        if frame.len() != self.tbuf.len() || out.bins() != self.cbuf.len() {
            return false;
        }
        self.tbuf.copy_from_slice(frame);
        if self
            .fwd
            .process_with_scratch(&mut self.tbuf, &mut self.cbuf, &mut self.scratch_f)
            .is_err()
        {
            return false;
        }
        for ((c, r), i) in self
            .cbuf
            .iter()
            .zip(out.re.iter_mut())
            .zip(out.im.iter_mut())
        {
            *r = c.re;
            *i = c.im;
        }
        true
    }

    /// Inverse of an accumulated spectrum; writes the LAST `B` samples of the `2B`
    /// result (the overlap-save valid part) into `out` (len B), adding if `add`.
    #[inline]
    pub fn inverse(&mut self, acc: &Spectrum, out: &mut [f32]) -> bool {
        if out.len() != self.block || acc.bins() != self.cbuf.len() {
            return false;
        }
        for ((c, r), i) in self.cbuf.iter_mut().zip(acc.re.iter()).zip(acc.im.iter()) {
            *c = Complex::new(*r, *i);
        }
        // DC and Nyquist of a real signal are real; drop round-off imaginary parts.
        if let Some(c) = self.cbuf.first_mut() {
            c.im = 0.0;
        }
        if let Some(c) = self.cbuf.last_mut() {
            c.im = 0.0;
        }
        if self
            .inv
            .process_with_scratch(&mut self.cbuf, &mut self.tbuf, &mut self.scratch_i)
            .is_err()
        {
            return false;
        }
        out.copy_from_slice(&self.tbuf[self.block..]);
        true
    }
}

/// f64 transforms for the hand-over between the HRTF stage and the DF EQ stage
/// (`SharedFir2`): the intermediate time signal is never rounded to f32. f32 rounding of
/// a time signal is a WHITE floor relative to its peak; the EQ then lifts it where it
/// boosts (+26 dB at 20 kHz, +31 dB below 40 Hz) relative to the unequalised content,
/// which measured -115 dB re output peak for the whole path. Rounding a SPECTRUM to f32
/// is relative per bin and harmless, so only these two transforms need f64.
pub struct BlockFft64 {
    block: usize,
    fwd: Arc<dyn RealToComplex<f64>>,
    inv: Arc<dyn ComplexToReal<f64>>,
    tbuf: Vec<f64>,
    cbuf: Vec<Complex<f64>>,
    scratch_f: Vec<Complex<f64>>,
    scratch_i: Vec<Complex<f64>>,
}

impl BlockFft64 {
    pub fn new(block: usize) -> Result<Self, ConvError> {
        if !block.is_power_of_two() || block < 16 {
            return Err(ConvError::BlockSize(block));
        }
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        Ok(BlockFft64 {
            block,
            tbuf: vec![0.0; 2 * block],
            cbuf: vec![Complex::new(0.0, 0.0); block + 1],
            scratch_f: fwd.make_scratch_vec(),
            scratch_i: inv.make_scratch_vec(),
            fwd,
            inv,
        })
    }
    /// Spectrum (f32 storage) of a `2B` f64 frame.
    #[inline]
    pub fn forward(&mut self, frame: &[f64], out: &mut Spectrum) -> bool {
        if frame.len() != self.tbuf.len() || out.bins() != self.cbuf.len() {
            return false;
        }
        self.tbuf.copy_from_slice(frame);
        if self
            .fwd
            .process_with_scratch(&mut self.tbuf, &mut self.cbuf, &mut self.scratch_f)
            .is_err()
        {
            return false;
        }
        for ((c, r), i) in self
            .cbuf
            .iter()
            .zip(out.re.iter_mut())
            .zip(out.im.iter_mut())
        {
            *r = c.re as f32;
            *i = c.im as f32;
        }
        true
    }
    /// Overlap-save inverse into f64: last `B` samples of the `2B` result.
    #[inline]
    pub fn inverse(&mut self, acc: &Spectrum, out: &mut [f64]) -> bool {
        if out.len() != self.block || acc.bins() != self.cbuf.len() {
            return false;
        }
        for ((c, r), i) in self.cbuf.iter_mut().zip(acc.re.iter()).zip(acc.im.iter()) {
            *c = Complex::new(*r as f64, *i as f64);
        }
        if let Some(c) = self.cbuf.first_mut() {
            c.im = 0.0;
        }
        if let Some(c) = self.cbuf.last_mut() {
            c.im = 0.0;
        }
        if self
            .inv
            .process_with_scratch(&mut self.cbuf, &mut self.tbuf, &mut self.scratch_i)
            .is_err()
        {
            return false;
        }
        out.copy_from_slice(&self.tbuf[self.block..]);
        true
    }
    /// Sample `B - 1` of the last [`BlockFft64::inverse`]'s full `2B` result. For an
    /// overlap-save accumulation (partitions of length B) it is wrap-free: this frame's own
    /// value of the sample just before the block (junction match, [`SharedFir2`]).
    #[inline]
    pub fn last_pre_block(&self) -> f64 {
        self.tbuf[self.block - 1]
    }
}

/// A full-length left/right IR pair cut into `P` partitions, as f32 spectra scaled 1/(2B).
#[derive(Clone)]
pub struct FilterPair {
    /// `parts[p] = [left, right]`.
    pub parts: Vec<[Spectrum; 2]>,
}

/// Cut a full-length IR into `ceil(len / block)` overlap-save partition spectra (f64
/// math, f32 storage), pre-scaled by `gain / (2B)`. An empty IR gives `parts` zero spectra.
pub fn partition_spectra(
    block: usize,
    ir: &[f64],
    gain: f64,
    parts: usize,
) -> Result<Vec<Spectrum>, ConvError> {
    if !block.is_power_of_two() || block < 16 {
        return Err(ConvError::BlockSize(block));
    }
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(2 * block);
    let mut t = fft.make_input_vec();
    let mut c = fft.make_output_vec();
    let scale = gain / (2 * block) as f64;
    let mut out = Vec::with_capacity(parts);
    for k in 0..parts {
        let mut spec = Spectrum::zeros(block + 1);
        t.fill(0.0);
        let start = (k * block).min(ir.len());
        let end = ((k + 1) * block).min(ir.len());
        // Partition k occupies the FIRST half of the 2B frame (overlap-save).
        t[..end - start].copy_from_slice(&ir[start..end]);
        fft.process(&mut t, &mut c)
            .map_err(|e| ConvError::Fft(e.to_string()))?;
        for (j, v) in c.iter().enumerate() {
            spec.re[j] = (v.re * scale) as f32;
            spec.im[j] = (v.im * scale) as f32;
        }
        out.push(spec);
    }
    Ok(out)
}

impl FilterPair {
    /// `ir` = [left, right] (may differ in length; zero-extended to the longer).
    /// `gain` is folded in (per-source calibration). f64 math, f32 storage.
    pub fn new(block: usize, ir: [&[f64]; 2], gain: f64) -> Result<Self, ConvError> {
        if !block.is_power_of_two() || block < 16 {
            return Err(ConvError::BlockSize(block));
        }
        let len = ir[0].len().max(ir[1].len());
        if len == 0 {
            return Err(ConvError::EmptyIr);
        }
        if !gain.is_finite() {
            return Err(ConvError::Params(format!("non-finite source gain {gain}")));
        }
        let p = len.div_ceil(block);
        let l = partition_spectra(block, ir[0], gain, p)?;
        let r = partition_spectra(block, ir[1], gain, p)?;
        Ok(FilterPair {
            parts: l.into_iter().zip(r).map(|(a, b)| [a, b]).collect(),
        })
    }
    pub fn partitions(&self) -> usize {
        self.parts.len()
    }
}

/// Frequency-domain delay line: the last `P` input spectra of one source, with the
/// occupied bin range of each slot (lets sparse feeds skip empty bins).
pub struct Fdl {
    slots: Vec<Spectrum>,
    range: Vec<(usize, usize)>,
    head: usize,
}

impl Fdl {
    pub fn new(parts: usize, bins: usize) -> Self {
        Fdl {
            slots: (0..parts.max(1)).map(|_| Spectrum::zeros(bins)).collect(),
            range: vec![(0, 0); parts.max(1)],
            head: 0,
        }
    }
    /// Advance one block; returns the (stale) newest slot for the caller to overwrite.
    /// The caller must set its range with [`Fdl::set_newest_range`].
    #[inline]
    pub fn advance(&mut self) -> &mut Spectrum {
        self.head = if self.head + 1 == self.slots.len() {
            0
        } else {
            self.head + 1
        };
        &mut self.slots[self.head]
    }
    /// Advance one block and zero the reused slot (only its previously occupied range,
    /// everything outside a slot's range is zero by invariant). Range reset to empty.
    #[inline]
    pub fn advance_clear(&mut self) {
        self.advance();
        let (lo, hi) = self.range[self.head];
        let s = &mut self.slots[self.head];
        let hi = hi.min(s.bins());
        if lo < hi {
            s.re[lo..hi].fill(0.0);
            s.im[lo..hi].fill(0.0);
        }
        self.range[self.head] = (0, 0);
    }
    #[inline]
    pub fn newest_mut(&mut self) -> &mut Spectrum {
        &mut self.slots[self.head]
    }
    #[inline]
    pub fn set_newest_range(&mut self, lo: usize, hi: usize) {
        self.range[self.head] = (lo, hi);
    }
    /// Spectrum `age` blocks old (0 = newest) and its occupied range.
    #[inline]
    pub fn get(&self, age: usize) -> (&Spectrum, (usize, usize)) {
        // No integer division on the hot path: age < len always (callers iterate
        // partitions of a filter built with the same partition count).
        let n = self.slots.len();
        let age = if age < n { age } else { age % n };
        let idx = if self.head >= age {
            self.head - age
        } else {
            self.head + n - age
        };
        (&self.slots[idx], self.range[idx])
    }
    pub fn len(&self) -> usize {
        self.slots.len()
    }
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    pub fn reset(&mut self) {
        self.slots.iter_mut().for_each(Spectrum::clear);
        self.range.iter_mut().for_each(|r| *r = (0, 0));
    }
}

/// Accumulate all partitions of `fdl` against `filt` into `acc`.
#[inline]
pub fn mac_fdl(acc: &mut [Spectrum; 2], fdl: &Fdl, filt: &FilterPair) {
    for (age, h) in filt.parts.iter().enumerate() {
        let (x, (lo, hi)) = fdl.get(age);
        mac2(acc, x, h, lo, hi);
    }
}

/// N independent sources, each with its own fixed HRIR pair, mixed to 2 ears.
pub struct Convolver {
    fft: BlockFft,
    frames: Vec<Vec<f32>>,
    fdls: Vec<Fdl>,
    filters: Vec<FilterPair>,
    acc: [Spectrum; 2],
    fault: bool,
}

impl Convolver {
    /// `irs[s] = [left, right]` (f64, at the graph rate), `gains[s]` linear per source.
    pub fn new(block: usize, irs: &[[&[f64]; 2]], gains: &[f64]) -> Result<Self, ConvError> {
        if irs.is_empty() || gains.len() != irs.len() {
            return Err(ConvError::NoSources);
        }
        let fft = BlockFft::new(block)?;
        let bins = block + 1;
        let filters = irs
            .iter()
            .zip(gains)
            .map(|(ir, &g)| FilterPair::new(block, *ir, g))
            .collect::<Result<Vec<_>, _>>()?;
        let fdls = filters
            .iter()
            .map(|f| Fdl::new(f.partitions(), bins))
            .collect();
        Ok(Convolver {
            frames: vec![vec![0.0; 2 * block]; irs.len()],
            fdls,
            filters,
            acc: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
            fft,
            fault: false,
        })
    }

    pub fn block(&self) -> usize {
        self.fft.block()
    }
    pub fn sources(&self) -> usize {
        self.filters.len()
    }
    pub fn partitions(&self) -> usize {
        self.filters
            .iter()
            .map(|f| f.partitions())
            .max()
            .unwrap_or(0)
    }
    /// Latched if any call was malformed or an FFT reported an error.
    pub fn fault(&self) -> bool {
        self.fault
    }

    /// Clear all signal state (input history, FDLs) AND the fault latch. No allocation.
    pub fn reset(&mut self) {
        self.frames.iter_mut().for_each(|f| f.fill(0.0));
        self.fdls.iter_mut().for_each(Fdl::reset);
        self.fault = false;
    }

    /// One block: `inputs[s]` (len B each) -> `out_l`, `out_r` (len B, overwritten).
    pub fn process(&mut self, inputs: &[&[f32]], out_l: &mut [f32], out_r: &mut [f32]) {
        if out_l.len() != self.fft.block() || out_r.len() != self.fft.block() {
            self.fail(out_l, out_r);
            return;
        }
        if !self.process_spectra(inputs) {
            self.fail(out_l, out_r);
            return;
        }
        let mut ok = self.fft.inverse(&self.acc[0], out_l);
        ok &= self.fft.inverse(&self.acc[1], out_r);
        if !ok {
            self.fail(out_l, out_r);
        }
    }

    /// One block up to (not including) the inverse FFT: the accumulated per-ear output
    /// spectra are then in [`Convolver::acc`]. Returns false (fault latched, `acc`
    /// zeroed) on a malformed call or FFT error.
    pub fn process_spectra(&mut self, inputs: &[&[f32]]) -> bool {
        let b = self.fft.block();
        if inputs.len() != self.filters.len() || inputs.iter().any(|x| x.len() != b) {
            self.fault = true;
            self.acc[0].clear();
            self.acc[1].clear();
            return false;
        }
        let mut ok = true;
        for ((frame, fdl), x) in self.frames.iter_mut().zip(&mut self.fdls).zip(inputs) {
            // frame = [previous block, current block]
            frame.copy_within(b.., 0);
            frame[b..].copy_from_slice(x);
            let slot = fdl.advance();
            ok &= self.fft.forward(frame, slot);
            fdl.set_newest_range(0, b + 1);
        }
        self.acc[0].clear();
        self.acc[1].clear();
        for (fdl, filt) in self.fdls.iter().zip(&self.filters) {
            mac_fdl(&mut self.acc, fdl, filt);
        }
        if !ok {
            self.fault = true;
            self.acc[0].clear();
            self.acc[1].clear();
        }
        ok
    }

    /// Accumulated output spectra of the last block (see [`Convolver::process_spectra`]).
    pub fn acc(&self) -> &[Spectrum; 2] {
        &self.acc
    }

    fn fail(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        self.fault = true;
        out_l.fill(0.0);
        out_r.fill(0.0);
    }
}

/// Complex MAC of two input spectra against ONE shared filter: `acc[e] += x[e] * h`.
#[inline]
fn mac_shared(acc: &mut [Spectrum; 2], x: [&Spectrum; 2], h: &Spectrum) {
    let [al, ar] = acc;
    mac_shared_kernel(
        &mut al.re, &mut al.im, &mut ar.re, &mut ar.im, &x[0].re, &x[0].im, &x[1].re, &x[1].im,
        &h.re, &h.im,
    );
}

/// Same structure (and vectorisation notes) as [`mac2_kernel`].
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn mac_shared_kernel(
    alr: &mut [f32],
    ali: &mut [f32],
    arr: &mut [f32],
    ari: &mut [f32],
    xlr: &[f32],
    xli: &[f32],
    xrr: &[f32],
    xri: &[f32],
    hr: &[f32],
    hi: &[f32],
) {
    const W: usize = 8;
    let n = alr.len();
    let (ali, arr, ari) = (&mut ali[..n], &mut arr[..n], &mut ari[..n]);
    let (xlr, xli, xrr, xri, hr, hi) = (
        &xlr[..n],
        &xli[..n],
        &xrr[..n],
        &xri[..n],
        &hr[..n],
        &hi[..n],
    );
    let m = n / W * W;
    let chunks = alr[..m]
        .as_chunks_mut::<W>()
        .0
        .iter_mut()
        .zip(ali[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(arr[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(ari[..m].as_chunks_mut::<W>().0.iter_mut())
        .zip(xlr[..m].as_chunks::<W>().0.iter())
        .zip(xli[..m].as_chunks::<W>().0.iter())
        .zip(xrr[..m].as_chunks::<W>().0.iter())
        .zip(xri[..m].as_chunks::<W>().0.iter())
        .zip(hr[..m].as_chunks::<W>().0.iter())
        .zip(hi[..m].as_chunks::<W>().0.iter());
    for (((((((((a0, a1), a2), a3), l0), l1), r0), r1), h0), h1) in chunks {
        for j in 0..W {
            a0[j] += l0[j] * h0[j] - l1[j] * h1[j];
            a1[j] += l0[j] * h1[j] + l1[j] * h0[j];
            a2[j] += r0[j] * h0[j] - r1[j] * h1[j];
            a3[j] += r0[j] * h1[j] + r1[j] * h0[j];
        }
    }
    for i in m..n {
        alr[i] += xlr[i] * hr[i] - xli[i] * hi[i];
        ali[i] += xlr[i] * hi[i] + xli[i] * hr[i];
        arr[i] += xrr[i] * hr[i] - xri[i] * hi[i];
        ari[i] += xrr[i] * hi[i] + xri[i] * hr[i];
    }
}

/// Two channels (the ears) through ONE shared full-length FIR, in place: the diffuse-field
/// EQ applied once to the summed HRTF output (identical to convolving every HRIR with it;
/// see `crate::eq`). UPOLS with the same block as the main engine: 0 samples latency.
pub struct SharedFir2 {
    fft: BlockFft,
    fft64: BlockFft64,
    frames: [Vec<f64>; 2],
    fdls: [Fdl; 2],
    parts: Vec<Spectrum>,
    acc: [Spectrum; 2],
    /// Junction match (D-202), `None` = off: correction shape (len B) subtracted, times the
    /// junction mismatch, from the start of each upstream block.
    junction: Option<Vec<f64>>,
    fault: bool,
}

/// Junction-match fade (samples) and compensating lobe length (samples, capped at B), D-202.
/// Measured (music + flick, in-band edge metric, B = 64 / 128 / 256): fade 2 1.31 / 1.06 /
/// 1.08, 3 1.17 / 1.05 / 1.08, 4-6 1.19 / 1.05 / 1.08; lobe 16 1.29 at B = 64, 48-64 1.17.
const JM_FADE: usize = 3;
const JM_LOBE: usize = 64;

impl SharedFir2 {
    /// Junction match (D-202; only for an upstream adaptive upmix, off by default): before
    /// the filter, each upstream block is spliced onto the previous one. The mismatch
    /// `d0` = this block's own (wrap-free) value of the previous block's last sample minus
    /// the value emitted then; the block start gets `-d0 · (f - k·l)`, `f` a short raised
    /// cosine fade (3 samples), `l` a 64-sample raised-cosine lobe, `k = Σf / Σl` (zero DC: the DF EQ's
    /// +24 dB LF boost would otherwise turn the corrections into an LF error). An LTI
    /// upstream (consistent frames) has `d0 = 0` to rounding: no change. Setup only (allocates).
    pub fn set_junction_match(&mut self, on: bool) {
        if !on {
            self.junction = None;
            return;
        }
        let b = self.fft.block();
        let rc = |n: usize, i: usize| {
            if i >= n {
                0.0
            } else {
                0.5 * (1.0 + (std::f64::consts::PI * (i + 1) as f64 / (n + 1) as f64).cos())
            }
        };
        let (nf, nl) = (JM_FADE.min(b), JM_LOBE.min(b));
        let f: Vec<f64> = (0..b).map(|i| rc(nf, i)).collect();
        let l: Vec<f64> = (0..b).map(|i| rc(nl, i)).collect();
        let k = f.iter().sum::<f64>() / l.iter().sum::<f64>();
        self.junction = Some(f.iter().zip(&l).map(|(a, c)| a - k * c).collect());
    }

    pub fn junction_match(&self) -> bool {
        self.junction.is_some()
    }
    pub fn new(block: usize, ir: &[f64], gain: f64) -> Result<Self, ConvError> {
        if ir.is_empty() {
            return Err(ConvError::EmptyIr);
        }
        let fft = BlockFft::new(block)?;
        let fft64 = BlockFft64::new(block)?;
        let p = ir.len().div_ceil(block);
        let parts = partition_spectra(block, ir, gain, p)?;
        let bins = block + 1;
        Ok(SharedFir2 {
            frames: [vec![0.0; 2 * block], vec![0.0; 2 * block]],
            fdls: [Fdl::new(p, bins), Fdl::new(p, bins)],
            parts,
            acc: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
            junction: None,
            fft,
            fft64,
            fault: false,
        })
    }
    pub fn partitions(&self) -> usize {
        self.parts.len()
    }
    pub fn fault(&self) -> bool {
        self.fault
    }
    pub fn reset(&mut self) {
        self.frames.iter_mut().for_each(|f| f.fill(0.0));
        self.fdls.iter_mut().for_each(Fdl::reset);
        self.fault = false;
    }

    /// Filter the output of an upstream overlap-save stage, given as its accumulated
    /// per-ear spectra (before their inverse FFT): inverse in f64, filter, write
    /// `out_l`/`out_r` (len B). The intermediate signal stays f64 (see [`BlockFft64`]).
    pub fn process_from_acc(&mut self, up: &[Spectrum; 2], out_l: &mut [f32], out_r: &mut [f32]) {
        self.process_from_acc_with(up, None, out_l, out_r);
    }

    /// As [`SharedFir2::process_from_acc`], plus `bypass`: 2B-frame spectra (same
    /// overlap-save layout) added to the output AFTER the filter, i.e. not filtered.
    /// Upmix v2 passthrough content joins here (it must not get the DF EQ).
    pub fn process_from_acc_with(
        &mut self,
        up: &[Spectrum; 2],
        bypass: Option<&[Spectrum; 2]>,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let b = self.fft.block();
        if out_l.len() != b || out_r.len() != b {
            self.fail(out_l, out_r);
            return;
        }
        let mut ok = true;
        for ((frame, fdl), spec) in self.frames.iter_mut().zip(&mut self.fdls).zip(up) {
            frame.copy_within(b.., 0);
            ok &= self.fft64.inverse(spec, &mut frame[b..]);
            if let Some(c) = &self.junction {
                let d0 = self.fft64.last_pre_block() - frame[b - 1];
                if d0.is_finite() {
                    for (y, w) in frame[b..].iter_mut().zip(c) {
                        *y -= d0 * w;
                    }
                }
            }
            let slot = fdl.advance();
            ok &= self.fft64.forward(frame, slot);
            fdl.set_newest_range(0, b + 1);
        }
        self.finish(ok, bypass, out_l, out_r);
    }

    /// As [`SharedFir2::process_from_acc_with`], but the filtered part goes to `out_*` and
    /// the `bypass` part (if any) is inverse-transformed separately into `byp_*` (zeros
    /// if `None`): the room model (`crate::room`) runs on the filtered part only. Costs
    /// two extra inverse FFTs when `bypass` is given. Used only with the room on; the
    /// room-off path keeps [`SharedFir2::process_from_acc_with`] (bit-identical output).
    pub fn process_from_acc_split(
        &mut self,
        up: &[Spectrum; 2],
        bypass: Option<&[Spectrum; 2]>,
        out_l: &mut [f32],
        out_r: &mut [f32],
        byp_l: &mut [f32],
        byp_r: &mut [f32],
    ) {
        let b = self.fft.block();
        if byp_l.len() != b || byp_r.len() != b {
            self.fail(out_l, out_r);
            return;
        }
        self.process_from_acc_with(up, None, out_l, out_r);
        match bypass {
            Some([kl, kr]) => {
                let ok = self.fft.inverse(kl, byp_l) & self.fft.inverse(kr, byp_r);
                if !ok {
                    self.fail(out_l, out_r);
                }
            }
            None => {
                byp_l.fill(0.0);
                byp_r.fill(0.0);
            }
        }
    }

    /// Filter one block of both channels given in the time domain (len B each), in place.
    pub fn process_inplace(&mut self, l: &mut [f32], r: &mut [f32]) {
        let b = self.fft.block();
        if l.len() != b || r.len() != b {
            self.fail(l, r);
            return;
        }
        let mut ok = true;
        for ((frame, fdl), x) in self.frames.iter_mut().zip(&mut self.fdls).zip([&*l, &*r]) {
            frame.copy_within(b.., 0);
            for (d, v) in frame[b..].iter_mut().zip(x) {
                *d = *v as f64;
            }
            let slot = fdl.advance();
            ok &= self.fft64.forward(frame, slot);
            fdl.set_newest_range(0, b + 1);
        }
        self.finish(ok, None, l, r);
    }

    fn finish(
        &mut self,
        mut ok: bool,
        bypass: Option<&[Spectrum; 2]>,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        self.acc[0].clear();
        self.acc[1].clear();
        let [fl, fr] = &self.fdls;
        for (age, h) in self.parts.iter().enumerate() {
            mac_shared(&mut self.acc, [fl.get(age).0, fr.get(age).0], h);
        }
        if let Some(byp) = bypass {
            for (a, k) in self.acc.iter_mut().zip(byp) {
                for (x, y) in a.re.iter_mut().zip(&k.re) {
                    *x += *y;
                }
                for (x, y) in a.im.iter_mut().zip(&k.im) {
                    *x += *y;
                }
            }
        }
        ok &= self.fft.inverse(&self.acc[0], out_l);
        ok &= self.fft.inverse(&self.acc[1], out_r);
        if !ok {
            self.fail(out_l, out_r);
        }
    }

    fn fail(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        self.fault = true;
        out_l.fill(0.0);
        out_r.fill(0.0);
    }
}

/// Exact linear convolution of two f64 sequences via FFT (setup / tests only; allocates).
/// Output length `a.len() + b.len() - 1`.
pub fn convolve_f64(a: &[f64], b: &[f64]) -> Vec<f64> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let n = a.len() + b.len() - 1;
    let nf = n.next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let f = planner.plan_fft_forward(nf);
    let i = planner.plan_fft_inverse(nf);
    let mut ta = f.make_input_vec();
    let mut tb = f.make_input_vec();
    ta[..a.len()].copy_from_slice(a);
    tb[..b.len()].copy_from_slice(b);
    let mut ca = f.make_output_vec();
    let mut cb = f.make_output_vec();
    // Lengths are consistent by construction; realfft only errors on length mismatch.
    if f.process(&mut ta, &mut ca).is_err() || f.process(&mut tb, &mut cb).is_err() {
        return Vec::new();
    }
    for (x, y) in ca.iter_mut().zip(&cb) {
        *x *= *y / nf as f64;
    }
    ca[0].im = 0.0;
    if let Some(c) = ca.last_mut() {
        c.im = 0.0;
    }
    let mut out = i.make_output_vec();
    if i.process(&mut ca, &mut out).is_err() {
        return Vec::new();
    }
    out.truncate(n);
    out
}

/// Naive direct-form reference convolution in f64 (test/nulltest only; O(N*L)).
pub fn direct_convolve(x: &[f32], h: &[f64], out: &mut [f64]) {
    for (n, o) in out.iter_mut().enumerate() {
        let mut s = 0.0f64;
        for (k, hk) in h.iter().enumerate().take(n + 1) {
            if let Some(&xv) = x.get(n - k) {
                s += xv as f64 * hk;
            }
        }
        *o += s;
    }
}
