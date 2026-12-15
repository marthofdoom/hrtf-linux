//! One complete real-time processing unit for one negotiated format: renderer + channel
//! plan + dry (bypass) path + block adapter + bypass fade. Built OFF the RT thread
//! ([`Engine::new`], allocates), then moved into the RT thread through a
//! [`crate::mailbox::Mailbox`]; [`Engine::run`] is allocation/lock/syscall free.

use crate::adapter::{AdaptError, BlockAdapter, BlockDsp, LANES, MAX_PLANES};
use crate::chmap::{MapKind, Plan};
use hrtf_core::render::{Faults, MAX_CHANNELS};
use hrtf_core::{AutoParams, AutoRenderer, Hrtf, Layout, RenderConfig, Renderer};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Per-ear dry mix: list of (core channel, gain), plus "exact copy" fast path.
#[derive(Debug, Clone)]
struct DryEar {
    terms: Vec<(usize, f32)>,
    /// Some(k): the ear is exactly core channel k (gain 1, no other term): bit-exact copy.
    copy: Option<usize>,
}

impl DryEar {
    fn new(dry: &[[f32; 2]], ear: usize) -> Self {
        let terms: Vec<(usize, f32)> = dry
            .iter()
            .enumerate()
            .filter(|(_, g)| g[ear] != 0.0)
            .map(|(k, g)| (k, g[ear]))
            .collect();
        let copy = match terms.as_slice() {
            [(k, g)] if *g == 1.0 => Some(*k),
            _ => None,
        };
        DryEar { terms, copy }
    }

    fn render(&self, src: &[&[f32]], out: &mut [f32]) {
        if let Some(k) = self.copy {
            out.copy_from_slice(src[k]);
        } else {
            out.fill(0.0);
            for &(k, g) in &self.terms {
                for (o, x) in out.iter_mut().zip(src[k]) {
                    *o += g * x;
                }
            }
        }
        // Bypass must never pass NaN/Inf to the device (the wet path has its own guard).
        for v in out.iter_mut() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
    }
}

/// The core renderer of an engine: one fixed layout, or `layout = "auto"` (D-250: a 7.1
/// plan whose content decides between the stereo upmix, 5.1 and 7.1).
enum Core {
    Fixed(Box<Renderer>),
    Auto(Box<AutoRenderer>),
}

impl Core {
    fn block(&self) -> usize {
        match self {
            Core::Fixed(r) => r.block(),
            Core::Auto(r) => r.block(),
        }
    }
    fn reset(&mut self) {
        match self {
            Core::Fixed(r) => r.reset(),
            Core::Auto(r) => r.reset(),
        }
    }
    #[inline]
    fn process(&mut self, src: &[&[f32]], l: &mut [f32], r: &mut [f32]) {
        match self {
            Core::Fixed(c) => c.process(src, l, r),
            Core::Auto(c) => c.process(src, l, r),
        }
    }
}

/// Renderer + plan + dry path for one block (implements [`BlockDsp`]).
pub struct Dsp {
    renderer: Core,
    plan: Plan,
    fold: [Vec<f32>; 2],
    dry: [DryEar; 2],
}

impl Dsp {
    fn new(renderer: Core, plan: Plan) -> Self {
        let b = renderer.block();
        let dry = [DryEar::new(&plan.dry, 0), DryEar::new(&plan.dry, 1)];
        Dsp {
            renderer,
            plan,
            fold: [vec![0.0; b], vec![0.0; b]],
            dry,
        }
    }
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
}

impl BlockDsp for Dsp {
    fn block(&self) -> usize {
        self.renderer.block()
    }

    fn process_block(&mut self, inputs: &[&[f32]], out: [&mut [f32]; LANES]) {
        let [wl, wr, dl, dr] = out;
        let mut refs: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
        let n = self.plan.layout.channels();
        if self.plan.kind == MapKind::FoldToStereo {
            let [fl, fr] = &mut self.fold;
            fl.fill(0.0);
            fr.fill(0.0);
            for (x, g) in inputs.iter().zip(&self.plan.fold) {
                if g[0] != 0.0 {
                    for (o, v) in fl.iter_mut().zip(x.iter()) {
                        *o += g[0] * v;
                    }
                }
                if g[1] != 0.0 {
                    for (o, v) in fr.iter_mut().zip(x.iter()) {
                        *o += g[1] * v;
                    }
                }
            }
            refs[0] = fl;
            refs[1] = fr;
        } else {
            for (k, r) in refs.iter_mut().enumerate().take(n) {
                *r = inputs.get(self.plan.src[k]).copied().unwrap_or(&[]);
            }
        }
        let src = &refs[..n];
        self.dry[0].render(src, dl);
        self.dry[1].render(src, dr);
        self.renderer.process(src, wl, wr);
    }
}

/// Linear crossfade position between wet (0) and dry (`len`).
#[derive(Debug, Clone, Copy)]
struct Fade {
    pos: u32,
    len: u32,
}

/// What a run did (the RT wrapper turns this into shared counters).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunReport {
    pub oversize: bool,
    /// Fatal fault detected this cycle (latched in the engine).
    pub fatal_now: bool,
}

pub struct Engine {
    /// Format generation this engine was built for.
    pub gen: u64,
    pub rate: u32,
    dsp: Dsp,
    adapter: BlockAdapter,
    lanes: [Vec<f32>; LANES],
    fade: Fade,
    faults: Arc<Faults>,
    fatal: bool,
}

/// Everything needed to build an engine (setup thread).
#[derive(Debug, Clone)]
pub struct EngineSpec {
    pub gen: u64,
    pub rate: u32,
    pub plan: Plan,
    pub render: RenderConfig,
    pub max_quantum: usize,
    pub fade_samples: u32,
    /// Start in bypass (fade position at dry) and fade in.
    pub start_dry: bool,
    /// `layout = "auto"` (D-250): used when the plan is a clean 7.1 (exact or reordered);
    /// any other negotiated format gets the plan's fixed renderer ([`Engine::is_auto`]).
    pub auto: Option<AutoParams>,
}

impl Engine {
    /// Setup only (allocates, may take tens of ms). `hrtf` must be prepared at `spec.rate`.
    pub fn new(hrtf: &Hrtf, spec: &EngineSpec) -> Result<Self, String> {
        let mut cfg = spec.render;
        cfg.layout = spec.plan.layout;
        let clean71 = spec.plan.layout == Layout::Surround71
            && matches!(spec.plan.kind, MapKind::Exact | MapKind::Reordered);
        let (renderer, faults) = match spec.auto.filter(|_| clean71) {
            Some(p) => {
                let r = AutoRenderer::new(hrtf, spec.rate as f64, cfg, p)
                    .map_err(|e| format!("auto renderer: {e:?}"))?;
                let f = r.faults();
                (Core::Auto(Box::new(r)), f)
            }
            None => {
                let r = Renderer::new(hrtf, spec.rate as f64, cfg)
                    .map_err(|e| format!("renderer: {e:?}"))?;
                let f = r.faults();
                (Core::Fixed(Box::new(r)), f)
            }
        };
        let b = renderer.block();
        let ch = spec.plan.in_channels;
        if ch == 0 || ch > MAX_PLANES {
            return Err(format!("{ch} channels not supported (max {MAX_PLANES})"));
        }
        let len = spec.fade_samples.max(1);
        let mut e = Engine {
            gen: spec.gen,
            rate: spec.rate,
            dsp: Dsp::new(renderer, spec.plan.clone()),
            adapter: BlockAdapter::new(ch, b, spec.max_quantum),
            lanes: std::array::from_fn(|_| crate::adapter::touched(spec.max_quantum)),
            fade: Fade {
                pos: if spec.start_dry { len } else { 0 },
                len,
            },
            faults,
            fatal: false,
        };
        e.prefault();
        Ok(e)
    }

    /// Run every code path once off the RT thread (no first-use page faults on the RT
    /// thread), then clear all signal state and counters.
    fn prefault(&mut self) {
        let ch = self.adapter.channels();
        let q = self.adapter.max_quantum();
        let b = self.dsp.block();
        let zeros = vec![0.0f32; q];
        for n in [q, (b / 2).max(1)] {
            let ins: Vec<&[f32]> = (0..ch).map(|_| &zeros[..n]).collect();
            let [l0, l1, l2, l3] = &mut self.lanes;
            let _ = self.adapter.run(
                &mut self.dsp,
                &ins,
                n,
                [&mut l0[..], &mut l1[..], &mut l2[..], &mut l3[..]],
            );
        }
        self.adapter.reset();
        self.dsp.renderer.reset();
        for l in &mut self.lanes {
            l.fill(0.0);
        }
    }

    pub fn channels(&self) -> usize {
        self.adapter.channels()
    }
    pub fn block(&self) -> usize {
        self.dsp.block()
    }
    pub fn plan(&self) -> &Plan {
        self.dsp.plan()
    }
    pub fn faults(&self) -> Arc<Faults> {
        Arc::clone(&self.faults)
    }
    pub fn latency(&self) -> usize {
        self.adapter.latency()
    }
    pub fn quantum(&self) -> usize {
        self.adapter.quantum()
    }
    pub fn quantum_changes(&self) -> u64 {
        self.adapter.quantum_changes()
    }
    pub fn fatal(&self) -> bool {
        self.fatal
    }
    /// True if this engine detects its layout from the content (D-250).
    pub fn is_auto(&self) -> bool {
        matches!(self.dsp.renderer, Core::Auto(_))
    }
    /// Auto engine: (`hrtf_core::Detected::code`, mode changes so far); `(0, 0)` for a
    /// fixed engine. Real-time safe.
    pub fn detected(&self) -> (u32, u64) {
        match &self.dsp.renderer {
            Core::Auto(r) => (r.detected().code(), r.transitions()),
            Core::Fixed(_) => (0, 0),
        }
    }
    /// Auto engine: host hint that no stream is linked to the sink (D-251). Real-time safe.
    pub fn set_no_streams(&mut self, v: bool) {
        if let Core::Auto(r) = &mut self.dsp.renderer {
            r.set_no_streams(v);
        }
    }
    pub fn max_quantum(&self) -> usize {
        self.adapter.max_quantum()
    }
    /// True while the output is (partly) the dry signal.
    pub fn dry_active(&self) -> bool {
        self.fade.pos > 0
    }

    /// One PipeWire cycle. `inputs` = buffer planes (negotiated order). Real-time safe.
    pub fn run(
        &mut self,
        inputs: &[&[f32]],
        frames: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
        bypass: bool,
    ) -> RunReport {
        let mut rep = RunReport::default();
        let [a, b, c, d] = &mut self.lanes;
        if self.adapter.run(
            &mut self.dsp,
            inputs,
            frames,
            [&mut a[..], &mut b[..], &mut c[..], &mut d[..]],
        ) == Err(AdaptError::Oversize)
        {
            rep.oversize = true;
            out_l[..frames].fill(0.0);
            out_r[..frames].fill(0.0);
            return rep;
        }
        if !self.fatal {
            // Fatal = the core cannot be trusted any more (malformed call or internal
            // error). Non-finite input/overflow are handled inside the core (zeroed,
            // counted) and are not fatal.
            let f = &self.faults;
            if f.internal.load(Ordering::Relaxed) + f.malformed.load(Ordering::Relaxed) > 0 {
                self.fatal = true;
                rep.fatal_now = true;
            }
        }
        let want_dry = bypass || self.fatal;
        let len = self.fade.len;
        let target = if want_dry { len } else { 0 };
        let (wl, wr, dl, dr) = (&a[..frames], &b[..frames], &c[..frames], &d[..frames]);
        if self.fade.pos == target {
            // Steady state: exact copy of one side (bit-exact bypass / wet).
            if target == 0 {
                out_l[..frames].copy_from_slice(wl);
                out_r[..frames].copy_from_slice(wr);
            } else {
                out_l[..frames].copy_from_slice(dl);
                out_r[..frames].copy_from_slice(dr);
            }
        } else {
            let inv = 1.0 / len as f32;
            for i in 0..frames {
                if self.fade.pos < target {
                    self.fade.pos += 1;
                } else if self.fade.pos > target {
                    self.fade.pos -= 1;
                }
                // End points are exact copies (bit-exact bypass / wet).
                if self.fade.pos == 0 {
                    out_l[i] = wl[i];
                    out_r[i] = wr[i];
                } else if self.fade.pos == len {
                    out_l[i] = dl[i];
                    out_r[i] = dr[i];
                } else {
                    let g = self.fade.pos as f32 * inv;
                    out_l[i] = wl[i] + (dl[i] - wl[i]) * g;
                    out_r[i] = wr[i] + (dr[i] - wr[i]) * g;
                }
            }
        }
        rep
    }
}
