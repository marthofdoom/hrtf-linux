//! The RT-thread side: owns the active [`Engine`], swaps in new ones from a mailbox,
//! hands old ones back for freeing elsewhere, and publishes counters. Everything in
//! [`RtState::process`] is allocation/lock/syscall free (`Instant::now` is the vDSO
//! `clock_gettime`, no kernel entry) and does not panic on any input.

use crate::engine::Engine;
use crate::mailbox::Mailbox;
use crate::shared::Shared;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub struct RtState {
    current: Option<Box<Engine>>,
    /// Old engine the RT thread could not hand back yet (return mailbox full).
    graveyard: Option<Box<Engine>>,
    to_rt: Arc<Mailbox<Engine>>,
    from_rt: Arc<Mailbox<Engine>>,
    shared: Arc<Shared>,
    last_q: usize,
    measure: bool,
}

impl RtState {
    pub fn new(
        to_rt: Arc<Mailbox<Engine>>,
        from_rt: Arc<Mailbox<Engine>>,
        shared: Arc<Shared>,
        measure: bool,
    ) -> Self {
        RtState {
            current: None,
            graveyard: None,
            to_rt,
            from_rt,
            shared,
            last_q: 0,
            measure,
        }
    }

    fn receive(&mut self) {
        if let Some(g) = self.graveyard.take() {
            if let Err(g) = self.from_rt.put(g) {
                self.graveyard = Some(g);
                return;
            }
        }
        if let Some(new) = self.to_rt.take() {
            let s = &self.shared;
            s.active_gen.store(new.gen, Ordering::Release);
            s.engine_rate.store(new.rate, Ordering::Relaxed);
            s.block.store(new.block() as u32, Ordering::Relaxed);
            s.fatal.store(new.fatal(), Ordering::Relaxed);
            Shared::bump(&s.swaps);
            if let Some(old) = self.current.replace(new) {
                if let Err(old) = self.from_rt.put(old) {
                    self.graveyard = Some(old);
                }
            }
        }
    }

    /// One graph cycle. `inputs` = capture planes (`frames` samples each); writes
    /// `frames` samples to both outputs. `period_ns` = this cycle's duration (for the
    /// load figure; 0 if unknown).
    pub fn process(
        &mut self,
        inputs: &[&[f32]],
        frames: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
        period_ns: u64,
    ) {
        // Per thread; cheap enough to assert every cycle (the data loop is ours).
        hrtf_core::rt::enable_ftz_daz();
        let frames = frames.min(out_l.len()).min(out_r.len());
        Shared::bump(&self.shared.cycles);
        self.receive();
        if frames != self.last_q {
            if self.last_q != 0 {
                Shared::bump(&self.shared.quantum_changes);
            }
            self.last_q = frames;
            self.shared.quantum.store(frames as u32, Ordering::Relaxed);
        }
        let fg = self.shared.format_gen.load(Ordering::Acquire);
        let bypass = self.shared.bypass.load(Ordering::Relaxed);
        let ok = inputs.iter().all(|x| x.len() >= frames);
        match &mut self.current {
            Some(e) if ok && e.gen == fg && e.channels() == inputs.len() => {
                let t0 = if self.measure {
                    Some(Instant::now())
                } else {
                    None
                };
                e.set_no_streams(self.shared.no_streams.load(Ordering::Relaxed));
                let rep = e.run(inputs, frames, out_l, out_r, bypass);
                let s = &self.shared;
                let (det, tr) = e.detected();
                s.detected.store(det, Ordering::Relaxed);
                s.auto_transitions.store(tr, Ordering::Relaxed);
                if let Some(t0) = t0 {
                    let ns = t0.elapsed().as_nanos() as u64;
                    s.dsp_ns_sum.fetch_add(ns, Ordering::Relaxed);
                    s.dsp_ns_max.fetch_max(ns, Ordering::Relaxed);
                    s.period_ns_sum.fetch_add(period_ns, Ordering::Relaxed);
                    Shared::bump(&s.dsp_cycles);
                }
                if rep.oversize {
                    Shared::bump(&s.oversize);
                }
                if rep.fatal_now {
                    s.fatal.store(true, Ordering::Relaxed);
                    Shared::bump(&s.fatal_events);
                }
                s.adapter_latency
                    .store(e.latency() as u32, Ordering::Relaxed);
                s.dry_active.store(e.dry_active(), Ordering::Relaxed);
            }
            _ => {
                Shared::bump(&self.shared.transitional);
                self.shared.dry_active.store(true, Ordering::Relaxed);
                passthrough(inputs, frames, out_l, out_r);
            }
        }
    }
}

/// Format-agnostic emergency passthrough (no engine for this format yet): mono is
/// duplicated, otherwise the first two planes go to L/R. Non-finite samples zeroed.
pub fn passthrough(inputs: &[&[f32]], frames: usize, out_l: &mut [f32], out_r: &mut [f32]) {
    let (l, r) = (&mut out_l[..frames], &mut out_r[..frames]);
    match inputs {
        [] => {
            l.fill(0.0);
            r.fill(0.0);
        }
        [m] if m.len() >= frames => {
            l.copy_from_slice(&m[..frames]);
            r.copy_from_slice(&m[..frames]);
        }
        [a, b, ..] if a.len() >= frames && b.len() >= frames => {
            l.copy_from_slice(&a[..frames]);
            r.copy_from_slice(&b[..frames]);
        }
        _ => {
            l.fill(0.0);
            r.fill(0.0);
        }
    }
    for v in l.iter_mut().chain(r.iter_mut()) {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
}
