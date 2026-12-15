//! Engine / RT wrapper tests against the real hrtf-core renderer:
//! * adaption is exact: any quantum sequence gives the core's block output, delayed by
//!   the reported latency, bit for bit;
//! * bypass is a bit-exact (stereo) passthrough, aligned with the wet path;
//! * fault latch, engine swap and the emergency passthrough;
//! * zero allocations on the RT path (counting allocator), including swaps.

use hrtf_core::{Hrtf, Layout, RenderConfig, Renderer};
use hrtf_pw::adapter::added_latency;
use hrtf_pw::chmap::{self, plan};
use hrtf_pw::engine::{Engine, EngineSpec};
use hrtf_pw::mailbox::Mailbox;
use hrtf_pw::rt::RtState;
use hrtf_pw::shared::Shared;
use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

struct Counting;
thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
    static ARMED: Cell<bool> = const { Cell::new(false) };
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: AllocLayout) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.with(|c| c.set(c.get() + 1));
        }
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: AllocLayout) {
        if ARMED.with(|a| a.get()) {
            ALLOCS.with(|c| c.set(c.get() + 1));
        }
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: AllocLayout, n: usize) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.with(|c| c.set(c.get() + 1));
        }
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;

fn armed<R>(f: impl FnOnce() -> R) -> (R, u64) {
    ALLOCS.with(|c| c.set(0));
    ARMED.with(|a| a.set(true));
    let r = f();
    ARMED.with(|a| a.set(false));
    (r, ALLOCS.with(|c| c.get()))
}

fn hrtf() -> &'static Hrtf {
    static H: OnceLock<Hrtf> = OnceLock::new();
    H.get_or_init(|| hrtf_core::prepare(&hrtf_core::default_hrir_path(), 48000.0).unwrap())
}

fn spec(layout: Layout, block: usize, max_q: usize, gen: u64) -> EngineSpec {
    let pos = chmap::positions_for(layout);
    EngineSpec {
        gen,
        rate: 48000,
        plan: plan(pos.len(), pos),
        render: RenderConfig::new(layout, true, block),
        max_quantum: max_q,
        fade_samples: 64,
        start_dry: false,
        auto: None,
    }
}

fn noise(n: usize, seed: u64) -> Vec<f32> {
    let mut s = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.5
        })
        .collect()
}

/// Reference: the renderer driven block by block directly.
fn reference(layout: Layout, block: usize, x: &[Vec<f32>]) -> (Vec<f32>, Vec<f32>) {
    let mut r = Renderer::new(hrtf(), 48000.0, RenderConfig::new(layout, true, block)).unwrap();
    let n = x[0].len() / block * block;
    let (mut l, mut rr) = (vec![0f32; n], vec![0f32; n]);
    for k in 0..n / block {
        let s = k * block..(k + 1) * block;
        let ins: Vec<&[f32]> = x.iter().map(|c| &c[s.clone()]).collect();
        let (a, b) = (&mut l[s.clone()], &mut rr[s.clone()]);
        r.process(&ins, a, b);
    }
    (l, rr)
}

fn run_engine(
    e: &mut Engine,
    x: &[Vec<f32>],
    quanta: &[usize],
    bypass: bool,
) -> (Vec<f32>, Vec<f32>) {
    let mut t = 0;
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let maxq = *quanta.iter().max().unwrap();
    let (mut ol, mut or) = (vec![0f32; maxq], vec![0f32; maxq]);
    for &q in quanta {
        let ins: Vec<&[f32]> = x.iter().map(|c| &c[t..t + q]).collect();
        e.run(&ins, q, &mut ol, &mut or, bypass);
        l.extend_from_slice(&ol[..q]);
        r.extend_from_slice(&or[..q]);
        t += q;
    }
    (l, r)
}

#[test]
fn adaption_is_bit_exact_for_fixed_quanta() {
    let b = 128;
    for layout in [Layout::Stereo, Layout::Surround71] {
        let x: Vec<Vec<f32>> = (0..layout.channels())
            .map(|c| noise(48000, c as u64 + 1))
            .collect();
        let (rl, rr) = reference(layout, b, &x);
        for q in [32usize, 64, 100, 128, 256, 1024] {
            let mut e = Engine::new(hrtf(), &spec(layout, b, 1024, 1)).unwrap();
            let nq = 40000 / q;
            let (l, r) = run_engine(&mut e, &x, &vec![q; nq], false);
            let p = added_latency(q, b);
            assert_eq!(e.latency(), p);
            let n = l.len().min(rl.len() + p);
            for i in 0..n {
                let (wl, wr) = if i < p {
                    (0.0, 0.0)
                } else {
                    (rl[i - p], rr[i - p])
                };
                assert!(
                    l[i] == wl && r[i] == wr,
                    "{layout:?} q {q} i {i}: {} vs {wl}",
                    l[i]
                );
            }
        }
    }
}

#[test]
fn bypass_is_bit_exact_stereo_passthrough() {
    let x = vec![noise(20000, 7), noise(20000, 8)];
    for q in [64usize, 128, 1024] {
        let mut e = Engine::new(hrtf(), &spec(Layout::Stereo, 128, 1024, 1)).unwrap();
        // Start in bypass: fade begins at wet, so run some cycles first.
        let nq = 16000 / q;
        let (l, r) = run_engine(&mut e, &x, &vec![q; nq], true);
        let p = added_latency(q, 128);
        // After the fade (64 samples) the output is the input delayed by p, exactly.
        for i in 256..l.len() {
            assert_eq!(l[i], x[0][i - p], "q {q} i {i}");
            assert_eq!(r[i], x[1][i - p]);
        }
    }
}

#[test]
fn surround_bypass_is_plain_downmix() {
    let layout = Layout::Surround51;
    let x: Vec<Vec<f32>> = (0..6).map(|c| noise(4096, c + 20)).collect();
    let mut s = spec(layout, 128, 256, 1);
    s.start_dry = true;
    let mut e = Engine::new(hrtf(), &s).unwrap();
    let (l, r) = run_engine(&mut e, &x, &[256; 16], true);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..l.len() {
        // FL FR FC LFE RL RR: L = FL + h FC + h RL (LFE dropped, D-016 reference).
        let wl = 0.0 + x[0][i] + h * x[2][i] + h * x[4][i];
        let wr = 0.0 + x[1][i] + h * x[2][i] + h * x[5][i];
        assert!(
            (l[i] - wl).abs() < 1e-6 && (r[i] - wr).abs() < 1e-6,
            "i {i}"
        );
    }
}

#[test]
fn reordered_positions_render_like_canonical() {
    // 7.1 delivered in ALSA order FL FR RL RR FC LFE SL SR must equal canonical order.
    let layout = Layout::Surround71;
    let x: Vec<Vec<f32>> = (0..8).map(|c| noise(8192, c + 40)).collect();
    let mut e0 = Engine::new(hrtf(), &spec(layout, 128, 256, 1)).unwrap();
    let (l0, r0) = run_engine(&mut e0, &x, &[256; 32], false);
    let alsa = [
        chmap::FL,
        chmap::FR,
        chmap::RL,
        chmap::RR,
        chmap::FC,
        chmap::LFE,
        chmap::SL,
        chmap::SR,
    ];
    let mut s = spec(layout, 128, 256, 1);
    s.plan = plan(8, &alsa);
    let mut e1 = Engine::new(hrtf(), &s).unwrap();
    let order = [0usize, 1, 4, 5, 2, 3, 6, 7]; // buffer channel i carries canonical order[i]
    let xb: Vec<Vec<f32>> = order.iter().map(|&k| x[k].clone()).collect();
    let (l1, r1) = run_engine(&mut e1, &xb, &[256; 32], false);
    assert_eq!(l0, l1);
    assert_eq!(r0, r1);
}

#[test]
fn fatal_fault_latches_bypass() {
    let x = vec![noise(8192, 3), noise(8192, 4)];
    let mut e = Engine::new(hrtf(), &spec(Layout::Stereo, 128, 256, 1)).unwrap();
    let _ = run_engine(&mut e, &x, &[256; 4], false);
    assert!(!e.fatal());
    e.faults().internal.fetch_add(1, Ordering::Relaxed);
    let (l, _) = run_engine(&mut e, &x, &[256; 4], false);
    assert!(e.fatal());
    // After the 64-sample fade the output is the dry input (latency 0 at q = 256).
    assert_eq!(&l[128..], &x[0][128..1024]);
}

#[test]
fn rt_swap_transitional_and_zero_alloc() {
    let to_rt = Arc::new(Mailbox::<Engine>::default());
    let from_rt = Arc::new(Mailbox::<Engine>::default());
    let shared = Arc::new(Shared::default());
    let mut rt = RtState::new(
        Arc::clone(&to_rt),
        Arc::clone(&from_rt),
        Arc::clone(&shared),
        true,
    );
    let x = [noise(1024, 5), noise(1024, 6)];
    let ins: Vec<&[f32]> = x.iter().map(|c| &c[..]).collect();
    let (mut l, mut r) = (vec![0f32; 1024], vec![0f32; 1024]);
    // No engine yet: emergency passthrough, counted.
    shared.format_gen.store(1, Ordering::Release);
    let (_, n) = armed(|| rt.process(&ins, 256, &mut l, &mut r, 5_333_333));
    assert_eq!(n, 0);
    assert_eq!(&l[..256], &x[0][..256]);
    assert_eq!(shared.counters().transitional, 1);
    // Engine 1 arrives.
    to_rt
        .put(Box::new(
            Engine::new(hrtf(), &spec(Layout::Stereo, 128, 1024, 1)).unwrap(),
        ))
        .ok()
        .unwrap();
    let e2 = Box::new(Engine::new(hrtf(), &spec(Layout::Stereo, 64, 1024, 1)).unwrap());
    let (_, n) = armed(|| {
        for q in [256usize, 256, 64, 64, 100, 1024, 1024] {
            rt.process(&ins, q, &mut l, &mut r, 0);
        }
        shared.bypass.store(true, Ordering::Relaxed);
        for _ in 0..4 {
            rt.process(&ins, 128, &mut l, &mut r, 0);
        }
        shared.bypass.store(false, Ordering::Relaxed);
        rt.process(&ins, 128, &mut l, &mut r, 0);
    });
    assert_eq!(n, 0, "allocations on the RT path");
    let c = shared.counters();
    assert_eq!((c.swaps, c.active_gen, c.transitional), (1, 1, 1));
    assert!(c.quantum_changes >= 4);
    // Swap to engine 2 (old one handed back, not freed on the RT path).
    to_rt.put(e2).ok().unwrap();
    let (_, n) = armed(|| rt.process(&ins, 128, &mut l, &mut r, 0));
    assert_eq!(n, 0);
    assert_eq!(shared.counters().swaps, 2);
    assert_eq!(shared.counters().block, 64);
    let old = from_rt.take().expect("old engine handed back");
    assert_eq!(old.block(), 128);
    drop(old);
    // Format change (gen 2) without a matching engine -> passthrough again.
    shared.format_gen.store(2, Ordering::Release);
    let (_, n) = armed(|| rt.process(&ins, 128, &mut l, &mut r, 0));
    assert_eq!(n, 0);
    assert_eq!(shared.counters().transitional, 2);
    assert!(shared.counters().dsp_cycles > 0);
}

/// `layout = "auto"` (D-250) through the engine: a 7.1 plan whose content decides. Stereo
/// content is the stereo layout's render bit for bit, 5.1 content the 5.1 layout's; the
/// detected mode is published; a non-7.1 plan falls back to its fixed renderer.
#[test]
fn auto_engine_detects_and_matches_the_fixed_layouts() {
    let b = 128;
    let auto_spec = |layout| {
        let mut s = spec(layout, b, 1024, 1);
        s.auto = Some(hrtf_core::AutoParams::default());
        s
    };
    let n = 1024 * 24;
    for (content, layout, code) in [(2usize, Layout::Stereo, 1u32), (6, Layout::Surround51, 2)] {
        let mut x: Vec<Vec<f32>> = (0..8).map(|c| noise(n, 70 + c as u64)).collect();
        for ch in x.iter_mut().skip(content) {
            ch.fill(0.0);
        }
        let (rl, rr) = reference(layout, b, &x[..content]);
        for q in [128usize, 1024] {
            let mut e = Engine::new(hrtf(), &auto_spec(Layout::Surround71)).unwrap();
            assert!(e.is_auto());
            assert_eq!(e.detected(), (1, 0), "starts as stereo");
            let (l, r) = run_engine(&mut e, &x, &vec![q; n / q], false);
            assert!(
                l == rl[..l.len()] && r == rr[..r.len()],
                "content {content} q {q}"
            );
            assert_eq!(e.detected().0, code);
            // The hint is plumbed through (silence + no streams -> stereo again).
            e.set_no_streams(true);
            let z = vec![vec![0f32; 1024 * 16]; 8];
            run_engine(&mut e, &z, &[1024; 16], false);
            assert_eq!(e.detected().0, 1);
        }
    }
    // Negotiated format is not 7.1: the plan's own fixed renderer, loudly logged by the node.
    assert!(!Engine::new(hrtf(), &auto_spec(Layout::Stereo))
        .unwrap()
        .is_auto());
    assert!(!Engine::new(hrtf(), &auto_spec(Layout::Surround51))
        .unwrap()
        .is_auto());
    let mut fixed = Engine::new(hrtf(), &spec(Layout::Surround71, b, 1024, 1)).unwrap();
    assert!(!fixed.is_auto());
    fixed.set_no_streams(true);
    assert_eq!(fixed.detected(), (0, 0));
}
