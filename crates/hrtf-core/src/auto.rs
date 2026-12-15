//! `layout = "auto"` (D-250..D-256): a 7.1 input (FL FR FC LFE RL RR SL SR) whose CONTENT
//! decides the rendering. Real-time contract as in [`crate::conv`].
//!
//! ```text
//! FL FR --(1 - s)--> stereo engine (the unchanged `Renderer`: LF split, upmix, DF EQ) --+
//! FL FR --s--------> fixed +-30 deg  \                                                   |
//! FC, RL RR, SL SR -> fixed speakers  > sparse HRIR bank -> DF EQ -> (+ LFE low-pass) ---+--> out
//! ```
//!
//! * Everything that is not FL/FR is ALWAYS rendered from its speaker direction, linearly
//!   and from its first sample (no gate, no threshold, no look-ahead). Detection only
//!   decides how the FRONT pair is rendered (`s`: stereo upmix or two speakers at +-30 deg)
//!   and which geometry the surrounds get (`t`: 5.1 = +-110 deg, 7.1 = +-150 / +-90 deg).
//! * Steady states are the existing renderers bit for bit: stereo = `Renderer(Stereo)`,
//!   5.1 / 7.1 = `Renderer(Surround51 / 71)` (same HRIRs, calibration gains, summation
//!   order, EQ and LFE code; idle parts are skipped, they would add exact zeros).
//!
//! # Switching rules (D-251)
//! * **Promote at once** (same block, zero added latency) when FC, LFE or a surround pair
//!   reaches `threshold` (-72 dBFS peak). The surround content itself never waited (it is
//!   on the always-on path); only FL/FR move from the upmix to +-30 deg, by a 40 ms linear
//!   crossfade of their INPUT (both engines ring out naturally: no click). If nothing was
//!   sounding in the stereo engine the switch is instant, so a surround stream that starts
//!   from silence is the exact fixed-layout render from its first sample.
//! * **5.1 -> 7.1** when both surround pairs have been above the threshold (a 5.1 stream
//!   uses one pair only, RL/RR or SL/SR, and that pair sits at +-110 deg). Same crossfade;
//!   a pair that was not sounding goes straight to its 7.1 direction.
//! * **A copy that stops matching** (a pair that was an exact copy of FL/FR, see below)
//!   promotes only after it has differed for `break_s` (50 ms, >= 3 blocks): a single
//!   glitched block breaks the match too. Until then only the difference `P - F` is
//!   rendered at +-110 deg, which is what the promotion crossfade starts from, so no
//!   content is delayed or dropped.
//! * **Demote only in silence**: all 8 channels below the threshold for `demote_gap_s`
//!   (0.25 s) AND (no surround evidence for `demote_quiet_s` (60 s) OR the host reports
//!   that no stream is linked any more, [`AutoRenderer::set_no_streams`]). A surround game
//!   whose fronts play alone therefore never changes while anything sounds, and a level
//!   or direction never flaps: there is exactly one audible transition per promotion.
//! * **Exact-copy surrounds** (RL == FL and RR == FR sample for sample, same for SL/SR: a
//!   stereo source duplicated by an up-matrix, e.g. XAudio2) carry no surround
//!   information: they are not evidence, and in the stereo state the copies are dropped
//!   (the stereo upmix renders the source once, as the stereo node would). After a
//!   promotion they are rendered literally, faded in with `s` (`R - (1 - s) F`).
//! * **Dither / noise below the threshold** on a non-front channel is rendered (linear
//!   path) but is not evidence.

use crate::conv::{mac_fdl, BlockFft, ConvError, Fdl, FilterPair, SharedFir2, Spectrum};
use crate::layout::Layout;
use crate::render::{
    all_finite, fixed_layout_sources, Faults, Lfe, RenderConfig, RenderInfo, Renderer, SourceInfo,
};
use crate::room::Room;
use crate::Hrtf;
use std::sync::Arc;

/// Input channels (7.1, [`Layout::Surround71`] order).
pub const AUTO_CHANNELS: usize = 8;
const FL: usize = 0;
const FR: usize = 1;
const FC: usize = 2;
const LFE: usize = 3;
/// First channel of surround pair 0 (RL RR) and pair 1 (SL SR).
const PAIR: [usize; 2] = [4, 6];

// Sparse-bank sources. A = the 5.1 set (5.1 gains, surrounds at +-110 deg), B = the 7.1
// set, each in its fixed layout's own order (bit-exact summation).
const A_FL: usize = 0;
const A_FC: usize = 2;
const A_SL: usize = 3;
const B_FL: usize = 5;
const B_FC: usize = 7;
/// B-set first source of pair 0 (back, +-150 deg) and pair 1 (side, +-90 deg).
const B_PAIR: [usize; 2] = [8, 10];
const N_SRC: usize = 12;
const N_A: usize = 5;

// Scratch buffers of the crossfade path.
const S_STL: usize = 0;
const S_STR: usize = 1;
/// Scratch index of bank source `i`.
const S_SRC: usize = 2;
const N_SCRATCH: usize = S_SRC + N_SRC;

/// Detection and switching parameters (D-251).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoParams {
    /// Peak (linear full scale) a non-front channel must reach to count as surround
    /// evidence. Default -72 dBFS: above 16-bit dither (-84 dBFS peak), below any audible
    /// sound. Content below it is still rendered.
    pub threshold: f32,
    /// Crossfade of the front pair / the surround geometry, seconds.
    pub fade_s: f64,
    /// No surround evidence for this long (seconds) allows a demotion at the next gap.
    pub demote_quiet_s: f64,
    /// All channels below the threshold for this long (seconds) = a gap.
    pub demote_gap_s: f64,
    /// A surround pair that was an exact copy of the fronts must differ from them for this
    /// long (seconds, at least 3 blocks) before that alone promotes (glitch guard, D-258).
    pub break_s: f64,
}

impl Default for AutoParams {
    fn default() -> Self {
        AutoParams {
            threshold: 2.511_886_4e-4,
            fade_s: 0.040,
            demote_quiet_s: 60.0,
            demote_gap_s: 0.25,
            break_s: 0.050,
        }
    }
}

/// What the content is currently taken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detected {
    Stereo,
    Surround51,
    Surround71,
}

impl Detected {
    pub fn name(self) -> &'static str {
        match self {
            Detected::Stereo => "stereo",
            Detected::Surround51 => "5.1",
            Detected::Surround71 => "7.1",
        }
    }
    /// Stable code for lock-free status publishing (0 is reserved for "not auto").
    pub fn code(self) -> u32 {
        match self {
            Detected::Stereo => 1,
            Detected::Surround51 => 2,
            Detected::Surround71 => 3,
        }
    }
    pub fn from_code(c: u32) -> Option<Self> {
        match c {
            1 => Some(Detected::Stereo),
            2 => Some(Detected::Surround51),
            3 => Some(Detected::Surround71),
            _ => None,
        }
    }
}

/// One source of the sparse bank.
struct Src {
    /// `[previous block, current block]`.
    frame: Vec<f32>,
    fdl: Fdl,
    filt: FilterPair,
    /// Blocks for which the FDL still holds a non-zero spectrum.
    live: usize,
    /// The frame's first half (after the next shift) is non-zero.
    half: bool,
}

/// [`crate::conv::Convolver`] with per-source idle skipping: a source whose input and
/// history are zero costs nothing and adds nothing. For the sources that are live the
/// arithmetic (frame, FFT, partition MAC, source order) is the `Convolver`'s.
struct Bank {
    fft: BlockFft,
    src: Vec<Src>,
    acc: [Spectrum; 2],
}

impl Bank {
    fn new(block: usize, irs: &[[&[f64]; 2]], gains: &[f64]) -> Result<Self, ConvError> {
        let fft = BlockFft::new(block)?;
        let bins = block + 1;
        let src = irs
            .iter()
            .zip(gains)
            .map(|(ir, &g)| {
                let filt = FilterPair::new(block, *ir, g)?;
                Ok(Src {
                    frame: vec![0.0; 2 * block],
                    fdl: Fdl::new(filt.partitions(), bins),
                    filt,
                    live: 0,
                    half: false,
                })
            })
            .collect::<Result<Vec<_>, ConvError>>()?;
        Ok(Bank {
            fft,
            src,
            acc: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
        })
    }

    fn reset(&mut self) {
        for s in &mut self.src {
            s.frame.fill(0.0);
            s.fdl.reset();
            s.live = 0;
            s.half = false;
        }
    }

    /// True if source `i` has nothing left to emit.
    fn idle(&self, i: usize) -> bool {
        self.src[i].live == 0 && !self.src[i].half
    }

    /// One block up to the accumulated spectra. `(any source live, FFTs ok)`.
    fn process(&mut self, inputs: &[Option<&[f32]>; N_SRC]) -> (bool, bool) {
        let b = self.fft.block();
        self.acc[0].clear();
        self.acc[1].clear();
        let (mut any, mut ok) = (false, true);
        for (s, x) in self.src.iter_mut().zip(inputs) {
            let x = x.filter(|x| x.len() == b && x.iter().any(|v| *v != 0.0));
            if x.is_some() || s.half {
                s.frame.copy_within(b.., 0);
                match x {
                    Some(x) => s.frame[b..].copy_from_slice(x),
                    None => s.frame[b..].fill(0.0),
                }
                let slot = s.fdl.advance();
                ok &= self.fft.forward(&s.frame, slot);
                s.fdl.set_newest_range(0, b + 1);
                s.live = s.fdl.len();
                s.half = x.is_some();
            } else if s.live > 0 {
                s.fdl.advance_clear();
                s.live -= 1;
            }
            if s.live > 0 {
                mac_fdl(&mut self.acc, &s.fdl, &s.filt);
                any = true;
            }
        }
        if !ok {
            self.acc[0].clear();
            self.acc[1].clear();
        }
        (any, ok)
    }
}

/// The fixed-speaker part: bank -> DF EQ -> room (optional) -> + LFE. Skips itself while
/// it has nothing to emit.
struct Sur {
    bank: Bank,
    eq: SharedFir2,
    lfe: Lfe,
    room: Option<Room>,
    /// Blocks the EQ (and room) still ring after the bank went silent.
    eq_tail: usize,
    eq_flush: usize,
    lfe_tail: usize,
    lfe_flush: usize,
}

impl Sur {
    fn reset(&mut self) {
        self.bank.reset();
        self.eq.reset();
        self.lfe.reset();
        if let Some(r) = &mut self.room {
            r.reset();
        }
        self.eq_tail = 0;
        self.lfe_tail = 0;
    }

    /// One block. Returns `(output written, ok)`; nothing is written while idle.
    fn process(
        &mut self,
        feeds: &[Option<&[f32]>; N_SRC],
        lfe_in: Option<&[f32]>,
        zeros: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> (bool, bool) {
        let (any, ok) = self.bank.process(feeds);
        if any {
            self.eq_tail = self.eq_flush;
        }
        if lfe_in.is_some() {
            self.lfe_tail = self.lfe_flush;
        }
        if self.eq_tail == 0 && self.lfe_tail == 0 {
            return (false, ok);
        }
        if self.eq_tail > 0 {
            self.eq.process_from_acc(&self.bank.acc, out_l, out_r);
            if let Some(room) = &mut self.room {
                room.process(out_l, out_r);
            }
            if !any {
                self.eq_tail -= 1;
                if self.eq_tail == 0 {
                    // Fully rung out: exact zero state, as after a reset.
                    self.eq.reset();
                    if let Some(r) = &mut self.room {
                        r.reset();
                    }
                }
            }
        } else {
            out_l.fill(0.0);
            out_r.fill(0.0);
        }
        if self.lfe_tail > 0 {
            self.lfe.process_add(lfe_in.unwrap_or(zeros), out_l, out_r);
            if lfe_in.is_none() {
                self.lfe_tail -= 1;
                if self.lfe_tail == 0 {
                    self.lfe.reset();
                }
            }
        }
        (true, ok && !self.eq.fault())
    }
}

/// Setup summary (logs, evidence).
#[derive(Debug, Clone)]
pub struct AutoInfo {
    /// The stereo engine's own setup.
    pub stereo: RenderInfo,
    /// The 12 fixed sources: 5.1 set (5), then the 7.1 set (7).
    pub sources: Vec<SourceInfo>,
    pub params: AutoParams,
    pub fade_samples: usize,
}

pub struct AutoRenderer {
    block: usize,
    st: Renderer,
    /// The stereo engine is reset and not run (fully surround, tails rung out).
    st_parked: bool,
    st_tail: usize,
    st_flush: usize,
    sur: Sur,
    thr: f32,
    fade: u32,
    quiet_blocks: u64,
    gap_blocks: u64,
    brk_blocks: u64,
    /// Consecutive blocks in which a copy pair did not match the fronts (stereo state).
    brk: u64,
    pair_flush: usize,
    /// 5.1 / 7.1 calibration gain ratio of FL, FR, FC (same HRIR in both sets).
    front_k: [f32; 3],
    /// Target of `s`: fronts are two speakers (surround content present).
    surround: bool,
    s_pos: u32,
    /// Surround pair (rear, side) seen above the threshold while `surround`.
    seen: [bool; 2],
    /// Target of `t`: 7.1 geometry.
    both: bool,
    t_pos: u32,
    /// Pair is an exact copy of the fronts: feed `P - (1 - s) F`.
    dedup: [bool; 2],
    /// Pair goes straight to its 7.1 source (it was not sounding at +-110 deg).
    direct: [bool; 2],
    quiet: u64,
    gap: u64,
    front_idle: usize,
    pair_idle: [usize; 2],
    no_streams: bool,
    /// Measurement hook: keep both crossfades half way (worst-case CPU).
    hold: bool,
    transitions: u64,
    clean: Vec<Vec<f32>>,
    scratch: Vec<Vec<f32>>,
    ramp_s: Vec<f32>,
    ramp_t: Vec<f32>,
    zeros: Vec<f32>,
    tmp: [Vec<f32>; 2],
    faults: Arc<Faults>,
    bank_fault: bool,
    info: AutoInfo,
}

#[inline]
fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |a, v| a.max(v.abs()))
}

/// Move `pos` towards 0 / `len` by `n` samples.
#[inline]
fn step(pos: u32, up: bool, n: u32, len: u32) -> u32 {
    if up {
        pos.saturating_add(n).min(len)
    } else {
        pos.saturating_sub(n)
    }
}

/// Per-sample ramp values of one block (value AFTER each sample's step).
fn fill_ramp(dst: &mut [f32], pos: u32, up: bool, len: u32) {
    let inv = 1.0 / len as f32;
    let mut p = pos;
    for d in dst {
        p = step(p, up, 1, len);
        *d = if p == 0 {
            0.0
        } else if p == len {
            1.0
        } else {
            p as f32 * inv
        };
    }
}

impl AutoRenderer {
    /// `cfg` is the stereo engine's configuration (`layout` is ignored; `upmix`, `block`,
    /// LF split, upmix parameters, room) plus the LFE settings of the surround part.
    /// `hrtf` must be prepared for `sample_rate`. Setup only (allocates).
    pub fn new(
        hrtf: &Hrtf,
        sample_rate: f64,
        cfg: RenderConfig,
        params: AutoParams,
    ) -> Result<Self, ConvError> {
        if !(params.threshold > 0.0
            && params.threshold.is_finite()
            && params.fade_s > 0.0
            && params.fade_s.is_finite()
            && params.demote_quiet_s >= 0.0
            && params.demote_gap_s >= 0.0
            && params.break_s >= 0.0)
        {
            return Err(ConvError::Params("auto layout parameters".into()));
        }
        let mut st_cfg = cfg;
        st_cfg.layout = Layout::Stereo;
        let st = Renderer::new(hrtf, sample_rate, st_cfg)?;
        let b = cfg.block;
        let set = &hrtf.set;
        let mut irs: Vec<[&[f64]; 2]> = Vec::with_capacity(N_SRC);
        let mut gains = Vec::with_capacity(N_SRC);
        let mut sources = Vec::with_capacity(N_SRC);
        for layout in [Layout::Surround51, Layout::Surround71] {
            for (spk, g) in fixed_layout_sources(hrtf, sample_rate, layout)? {
                irs.push([set.ir(spk.measurement, 0), set.ir(spk.measurement, 1)]);
                gains.push(g);
                sources.push(SourceInfo {
                    label: format!("{} ch{} @ {}°", layout.name(), spk.channel, spk.used_az_deg),
                    measurement: spk.measurement,
                    gain: g,
                });
            }
        }
        if irs.len() != N_SRC {
            return Err(ConvError::Setup("auto layout: source count".into()));
        }
        let front_k: [f32; 3] = std::array::from_fn(|i| (gains[A_FL + i] / gains[B_FL + i]) as f32);
        if (0..3).any(|i| sources[A_FL + i].measurement != sources[B_FL + i].measurement) {
            return Err(ConvError::Setup("auto layout: front sources differ".into()));
        }
        let bank = Bank::new(b, &irs, &gains)?;
        let eq = SharedFir2::new(b, &hrtf.eq_fir, 1.0)?;
        let room = match cfg.room {
            Some(p) => Some(Room::new(sample_rate, b, p, None)?),
            None => None,
        };
        let blocks = |secs: f64| (secs * sample_rate / b as f64).ceil() as usize;
        // The room's tail is not bounded by a partition count: allow 2 s.
        let room_blocks = if room.is_some() { blocks(2.0) } else { 0 };
        let hrir_parts = set.ir_len().div_ceil(b);
        let eq_flush = eq.partitions() + 2 + room_blocks;
        let st_flush = st.info().eq_partitions + hrir_parts + 4 + blocks(0.5) + room_blocks;
        let fade = ((params.fade_s * sample_rate).round() as u32).max(1);
        let info = AutoInfo {
            stereo: st.info().clone(),
            sources,
            params,
            fade_samples: fade as usize,
        };
        Ok(AutoRenderer {
            block: b,
            faults: st.faults(),
            st,
            st_parked: false,
            st_tail: 0,
            st_flush,
            sur: Sur {
                bank,
                eq,
                lfe: Lfe::new(LFE, sample_rate, cfg.lfe_cutoff_hz, cfg.lfe_gain_db),
                room,
                eq_tail: 0,
                eq_flush,
                lfe_tail: 0,
                lfe_flush: blocks(0.5).max(1),
            },
            thr: params.threshold,
            fade,
            quiet_blocks: blocks(params.demote_quiet_s) as u64,
            gap_blocks: (blocks(params.demote_gap_s) as u64).max(1),
            brk_blocks: (blocks(params.break_s) as u64 + 1).max(3),
            brk: 0,
            pair_flush: hrir_parts + 2,
            front_k,
            surround: false,
            s_pos: 0,
            seen: [false; 2],
            both: false,
            t_pos: 0,
            dedup: [false; 2],
            direct: [false; 2],
            quiet: 0,
            gap: 0,
            front_idle: usize::MAX / 2,
            pair_idle: [usize::MAX / 2; 2],
            no_streams: false,
            hold: false,
            transitions: 0,
            clean: vec![vec![0.0; b]; AUTO_CHANNELS],
            scratch: vec![vec![0.0; b]; N_SCRATCH],
            ramp_s: vec![0.0; b],
            ramp_t: vec![0.0; b],
            zeros: vec![0.0; b],
            tmp: [vec![0.0; b], vec![0.0; b]],
            bank_fault: false,
            info,
        })
    }

    pub fn block(&self) -> usize {
        self.block
    }
    pub fn channels(&self) -> usize {
        AUTO_CHANNELS
    }
    pub fn info(&self) -> &AutoInfo {
        &self.info
    }
    /// 0 beyond the host block, in every state and during every transition.
    pub fn latency_samples(&self) -> usize {
        0
    }
    pub fn faults(&self) -> Arc<Faults> {
        Arc::clone(&self.faults)
    }
    pub fn fault(&self) -> bool {
        self.st.fault() || self.bank_fault || self.sur.eq.fault()
    }
    /// What the content is taken for right now (the target of a running crossfade).
    pub fn detected(&self) -> Detected {
        match (self.surround, self.both) {
            (false, _) => Detected::Stereo,
            (true, false) => Detected::Surround51,
            (true, true) => Detected::Surround71,
        }
    }
    /// Mode changes since construction / reset (stereo <-> surround, 5.1 -> 7.1).
    pub fn transitions(&self) -> u64 {
        self.transitions
    }
    /// True while a crossfade is running.
    pub fn fading(&self) -> bool {
        (self.s_pos != 0 && self.s_pos != self.fade) || (self.t_pos != 0 && self.t_pos != self.fade)
    }
    /// Host hint (off the audio thread's decision path; a plain store): no stream is
    /// linked to the sink any more, so the next gap may demote without the long wait.
    pub fn set_no_streams(&mut self, v: bool) {
        self.no_streams = v;
    }

    /// Measurement only (`hrtfctl bench`, CPU worst case): hold both crossfades half way,
    /// so every block runs the stereo engine, all 12 fixed sources and the per-sample
    /// feed mix. Not a rendering mode.
    #[doc(hidden)]
    pub fn hold_crossfade(&mut self, on: bool) {
        self.hold = on;
    }

    /// Clear all signal and detection state and the fault counters. No allocation.
    pub fn reset(&mut self) {
        self.reset_state();
        self.st.reset();
        self.bank_fault = false;
    }

    fn reset_state(&mut self) {
        self.st.reset_state();
        self.sur.reset();
        self.st_parked = false;
        self.st_tail = 0;
        self.surround = false;
        self.s_pos = 0;
        self.seen = [false; 2];
        self.both = false;
        self.t_pos = 0;
        self.dedup = [false; 2];
        self.direct = [false; 2];
        self.quiet = 0;
        self.gap = 0;
        self.brk = 0;
        self.front_idle = usize::MAX / 2;
        self.pair_idle = [usize::MAX / 2; 2];
    }

    /// One block: `inputs` = FL FR FC LFE RL RR SL SR, each len B. Outputs len B.
    /// Never produces NaN/Inf (guards as in [`Renderer::process`]).
    // Channel / pair / ear indices address several parallel arrays: index loops read best.
    #[allow(clippy::needless_range_loop)]
    pub fn process(&mut self, inputs: &[&[f32]], out_l: &mut [f32], out_r: &mut [f32]) {
        let b = self.block;
        if inputs.len() != AUTO_CHANNELS
            || inputs.iter().any(|x| x.len() != b)
            || out_l.len() != b
            || out_r.len() != b
        {
            Faults::bump(&self.faults.malformed);
            out_l.fill(0.0);
            out_r.fill(0.0);
            return;
        }
        let mut x: [&[f32]; AUTO_CHANNELS] = [&[]; AUTO_CHANNELS];
        if inputs.iter().all(|c| all_finite(c)) {
            x.copy_from_slice(inputs);
        } else {
            Faults::bump(&self.faults.nonfinite_input_blocks);
            for (dst, src) in self.clean.iter_mut().zip(inputs) {
                for (d, s) in dst.iter_mut().zip(src.iter()) {
                    *d = if s.is_finite() { *s } else { 0.0 };
                }
            }
            for (r, c) in x.iter_mut().zip(&self.clean) {
                *r = c;
            }
        }

        // ---- measure this block
        let mut pk = [0.0f32; AUTO_CHANNELS];
        for (p, c) in pk.iter_mut().zip(&x) {
            *p = peak(c);
        }
        let thr = self.thr;
        let front_nz = pk[FL] > 0.0 || pk[FR] > 0.0;
        let mut pair_nz = [false; 2];
        let mut pair_loud = [false; 2];
        let mut dup = [false; 2];
        for p in 0..2 {
            let c = PAIR[p];
            pair_nz[p] = pk[c] > 0.0 || pk[c + 1] > 0.0;
            pair_loud[p] = pk[c] >= thr || pk[c + 1] >= thr;
            dup[p] = pair_nz[p] && x[c] == x[FL] && x[c + 1] == x[FR];
        }
        let evidence = pk[FC] >= thr
            || pk[LFE] >= thr
            || (pair_loud[0] && !dup[0])
            || (pair_loud[1] && !dup[1]);
        self.quiet = if evidence {
            0
        } else {
            self.quiet.saturating_add(1)
        };
        self.gap = if pk.iter().all(|p| *p < thr) {
            self.gap.saturating_add(1)
        } else {
            0
        };

        // ---- state transitions (D-251)
        if !self.surround {
            // A pair that was an exact copy of the fronts and stopped matching is weaker
            // evidence than new content: one glitched block on either side (xrun, graph
            // hiccup) breaks the match too. It must last `brk_blocks` before it promotes;
            // meanwhile the pair stays "copy" and only its difference `P - F` is rendered
            // (below), so nothing is delayed or lost.
            let mut fresh = pk[FC] >= thr || pk[LFE] >= thr;
            let mut broke = false;
            for p in 0..2 {
                if pair_loud[p] && !dup[p] {
                    if self.dedup[p] {
                        broke = true;
                    } else {
                        fresh = true;
                    }
                }
            }
            self.brk = if broke { self.brk.saturating_add(1) } else { 0 };
            if fresh || self.brk >= self.brk_blocks {
                self.brk = 0;
                self.surround = true;
                self.transitions += 1;
                for p in 0..2 {
                    // `dedup` still holds the previous block's copies.
                    self.dedup[p] = (self.dedup[p] || dup[p]) && pair_nz[p];
                }
                if self.front_idle >= self.st_flush {
                    // Nothing is sounding in the stereo engine: no crossfade needed.
                    self.s_pos = self.fade;
                    self.st_tail = 0;
                }
            } else {
                for p in 0..2 {
                    // A breaking pair keeps its copy status while it is being confirmed.
                    self.dedup[p] = dup[p] || (broke && self.dedup[p] && pair_loud[p]);
                }
            }
        } else if self.s_pos == self.fade
            && self.gap >= self.gap_blocks
            && (self.no_streams || self.quiet >= self.quiet_blocks)
        {
            self.surround = false;
            self.transitions += 1;
            self.seen = [false; 2];
            self.both = false;
            self.direct = [false; 2];
            self.dedup = dup;
        } else {
            for p in 0..2 {
                self.dedup[p] &= pair_nz[p];
            }
        }
        if self.surround {
            self.seen[0] |= pair_loud[0];
            self.seen[1] |= pair_loud[1];
            if self.seen[0] && self.seen[1] && !self.both {
                self.both = true;
                self.transitions += 1;
                for p in 0..2 {
                    self.direct[p] = self.pair_idle[p] >= self.pair_flush;
                }
                if (0..N_A).all(|i| self.sur.bank.idle(i)) {
                    // Nothing is sounding from the 5.1 set.
                    self.t_pos = self.fade;
                }
            }
        }
        if self.hold {
            self.surround = true;
            self.both = true;
            self.s_pos = self.fade / 2;
            self.t_pos = self.fade / 2;
        }
        let (s0, t0) = (self.s_pos, self.t_pos);
        let nb = if self.hold {
            0
        } else {
            b.min(u32::MAX as usize) as u32
        };
        let s1 = step(s0, self.surround, nb, self.fade);
        let t1 = step(t0, self.both, nb, self.fade);
        self.s_pos = s1;
        self.t_pos = t1;
        let fade = self.fade;
        let steady = |a: u32, z: u32| a == z && (a == 0 || a == fade);

        // ---- stereo engine bookkeeping
        if s0 < fade {
            self.st_parked = false;
            self.st_tail = self.st_flush;
        } else if !self.st_parked {
            if self.st_tail == 0 {
                self.st.reset_state();
                self.st_parked = true;
            } else {
                self.st_tail -= 1;
            }
        }

        // ---- feeds
        let (dedup, direct) = (self.dedup, self.direct);
        let mut feeds: [Option<&[f32]>; N_SRC] = [None; N_SRC];
        let mut st_in: [&[f32]; 2] = [&self.zeros, &self.zeros];
        let scratch = &mut self.scratch;
        // Did pair p put anything into the +-110 deg sources this block?
        let mut pair_fed = [false; 2];
        if steady(s0, s1) && steady(t0, t1) && !(s0 == 0 && t0 == fade) {
            if s0 == 0 {
                st_in = [x[FL], x[FR]];
            }
            if t0 == fade {
                // 7.1: every channel on its own source.
                feeds[B_FL] = Some(x[FL]);
                feeds[B_FL + 1] = Some(x[FR]);
                feeds[B_FC] = Some(x[FC]);
                for p in 0..2 {
                    feeds[B_PAIR[p]] = Some(x[PAIR[p]]);
                    feeds[B_PAIR[p] + 1] = Some(x[PAIR[p] + 1]);
                }
            } else {
                if s0 == fade {
                    feeds[A_FL] = Some(x[FL]);
                    feeds[A_FL + 1] = Some(x[FR]);
                }
                feeds[A_FC] = Some(x[FC]);
                // Both pairs share the +-110 deg sources; exact copies are dropped in
                // the stereo state (`P - (1 - s) F` at s = 0 is exactly zero).
                // A copy pair whose match broke this block (being confirmed, see the
                // transitions above) contributes its difference `P - F` alone.
                let mut diff = [false; 2];
                for p in 0..2 {
                    diff[p] = s0 == 0 && dedup[p] && pair_nz[p] && !dup[p];
                    pair_fed[p] = pair_nz[p] && (diff[p] || !(s0 == 0 && dedup[p]));
                }
                match (pair_fed, diff) {
                    ([true, false], [false, _]) => {
                        feeds[A_SL] = Some(x[PAIR[0]]);
                        feeds[A_SL + 1] = Some(x[PAIR[0] + 1]);
                    }
                    ([false, true], [_, false]) => {
                        feeds[A_SL] = Some(x[PAIR[1]]);
                        feeds[A_SL + 1] = Some(x[PAIR[1] + 1]);
                    }
                    ([false, false], _) => {}
                    _ => {
                        for e in 0..2 {
                            let dst = &mut scratch[S_SRC + A_SL + e];
                            dst.fill(0.0);
                            for p in 0..2 {
                                if !pair_fed[p] {
                                    continue;
                                }
                                for (i, d) in dst.iter_mut().enumerate() {
                                    let mut v = x[PAIR[p] + e][i];
                                    if diff[p] {
                                        v -= x[FL + e][i];
                                    }
                                    *d += v;
                                }
                            }
                        }
                        let (l, r) = scratch[S_SRC + A_SL..].split_at(1);
                        feeds[A_SL] = Some(&l[0]);
                        feeds[A_SL + 1] = Some(&r[0]);
                    }
                }
            }
        } else {
            // Crossfade: every feed computed per sample.
            fill_ramp(&mut self.ramp_s, s0, self.surround, fade);
            fill_ramp(&mut self.ramp_t, t0, self.both, fade);
            // Fronts and centre keep their direction in both geometries; only the
            // calibration gain differs (5.1 / 7.1 = `k`). During a geometry fade they go
            // to the 7.1 sources alone with the gain ramped `k -> 1`: the same output as
            // crossfading the two sets (to f32 rounding) with three sources fewer.
            let geo = !(t0 == 0 && t1 == 0);
            let k = self.front_k;
            for i in 0..b {
                let (s, t) = (self.ramp_s[i], self.ramp_t[i]);
                let f = [x[FL][i], x[FR][i]];
                let fc = x[FC][i];
                let mut sur110 = [0.0f32; 2];
                for p in 0..2 {
                    let w = if direct[p] { 1.0 } else { t };
                    for e in 0..2 {
                        let mut v = x[PAIR[p] + e][i];
                        if dedup[p] {
                            v -= (1.0 - s) * f[e];
                        }
                        sur110[e] += v * (1.0 - w);
                        scratch[S_SRC + B_PAIR[p] + e][i] = v * w;
                    }
                }
                let (af, bf) = if geo { (B_FL, B_FC) } else { (A_FL, A_FC) };
                for e in 0..2 {
                    let g = if geo { t + (1.0 - t) * k[e] } else { 1.0 };
                    scratch[S_STL + e][i] = f[e] * (1.0 - s);
                    scratch[S_SRC + af + e][i] = f[e] * s * g;
                    scratch[S_SRC + A_SL + e][i] = sur110[e];
                }
                scratch[S_SRC + bf][i] = fc * if geo { t + (1.0 - t) * k[2] } else { 1.0 };
            }
            debug_assert_eq!(S_STR, S_STL + 1);
            st_in = [&scratch[S_STL], &scratch[S_STR]];
            for (i, f) in feeds.iter_mut().enumerate() {
                // The front / centre sources of the set that is not fed stay silent.
                let unused = if geo {
                    i < A_SL
                } else {
                    (B_FL..=B_FC).contains(&i)
                };
                if !unused {
                    *f = Some(&scratch[S_SRC + i]);
                }
            }
            for p in 0..2 {
                pair_fed[p] = pair_nz[p] && !direct[p];
            }
        }

        // ---- render
        let lfe_in = (pk[LFE] > 0.0).then_some(x[LFE]);
        let (wrote, ok) = if self.st_parked {
            let (wrote, ok) = self.sur.process(&feeds, lfe_in, &self.zeros, out_l, out_r);
            if !wrote {
                out_l.fill(0.0);
                out_r.fill(0.0);
            }
            (wrote, ok)
        } else {
            self.st.process(&st_in, out_l, out_r);
            let [tl, tr] = &mut self.tmp;
            let (wrote, ok) = self.sur.process(&feeds, lfe_in, &self.zeros, tl, tr);
            if wrote {
                for (o, v) in out_l.iter_mut().zip(tl.iter()) {
                    *o += *v;
                }
                for (o, v) in out_r.iter_mut().zip(tr.iter()) {
                    *o += *v;
                }
            }
            (wrote, ok)
        };
        if !ok && !self.bank_fault {
            self.bank_fault = true;
            Faults::bump(&self.faults.internal);
        }

        // ---- idle trackers
        self.front_idle = if front_nz {
            0
        } else {
            self.front_idle.saturating_add(1)
        };
        for p in 0..2 {
            self.pair_idle[p] = if pair_fed[p] {
                0
            } else {
                self.pair_idle[p].saturating_add(1)
            };
        }
        if self.surround && s1 == fade {
            self.dedup = [false; 2];
        }
        if !self.both && t1 == 0 {
            self.direct = [false; 2];
        }

        // Output guard: finite input can still overflow f32. The inner renderer has its
        // own (it already counted and reset itself); this one covers the sum.
        if (wrote || !self.st_parked) && !(all_finite(out_l) && all_finite(out_r)) {
            Faults::bump(&self.faults.nonfinite_output_blocks);
            out_l.fill(0.0);
            out_r.fill(0.0);
            self.reset_state();
        }
    }
}
