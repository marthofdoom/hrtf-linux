//! process() must not allocate: counting global allocator, armed only on this thread
//! while blocks are being processed. One #[test] in this binary on purpose.
mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};
use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
thread_local! { static ARMED: Cell<bool> = const { Cell::new(false) }; }

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: AllocLayout) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: AllocLayout) {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: AllocLayout, n: usize) -> *mut u8 {
        if ARMED.with(|a| a.get()) {
            ALLOCS.fetch_add(1, Ordering::SeqCst);
        }
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[test]
fn process_is_allocation_free() {
    let set = kemar();
    let configs = [
        (Layout::Mono, false),
        (Layout::Stereo, false),
        (Layout::Stereo, true),
        (Layout::Surround51, false),
        (Layout::Surround71, false),
    ];
    let rooms = [None, hrtf_core::RoomPreset::Medium.params()];
    for &b in &[64usize, 128, 256] {
        for (&(layout, upmix), room) in configs
            .iter()
            .flat_map(|c| rooms.iter().map(move |r| (c, *r)))
        {
            let mut cfg = RenderConfig::new(layout, upmix, b);
            cfg.room = room;
            let mut r = Renderer::new(set, FS, cfg).unwrap();
            let ch = layout.channels();
            // Noise plus a loud click, a NaN, an Inf and a subnormal: every guard path.
            let mut inputs: Vec<Vec<f32>> = (0..ch).map(|c| noise(b * 64, c as u64, 0.5)).collect();
            inputs[0][b * 20 + 3] = 0.99;
            inputs[0][b * 30 + 1] = f32::NAN;
            inputs[ch - 1][b * 31 + 2] = f32::INFINITY;
            inputs[0][b * 40 + 9] = 1.0e-40;
            let mut ol = vec![0.0f32; b];
            let mut or = vec![0.0f32; b];
            let big = vec![3.0e38f32; b];
            let huge: Vec<&[f32]> = (0..ch).map(|_| &big[..]).collect();
            // Slices prepared outside the armed region.
            let blocks: Vec<Vec<&[f32]>> = (0..64)
                .map(|k| inputs.iter().map(|x| &x[k * b..(k + 1) * b]).collect())
                .collect();
            ALLOCS.store(0, Ordering::SeqCst);
            ARMED.with(|a| a.set(true));
            for refs in &blocks {
                r.process(refs, &mut ol, &mut or);
            }
            // Also the malformed-call path (fault, zero output), the overflow path (zero +
            // state reset) and reset() must not allocate.
            r.process(&blocks[0][..1], &mut ol, &mut or);
            r.process(&huge, &mut ol, &mut or);
            r.reset();
            ARMED.with(|a| a.set(false));
            let n = ALLOCS.load(Ordering::SeqCst);
            assert_eq!(
                n,
                0,
                "{} upmix={upmix} room={} B={b}: {n} allocations",
                layout.name(),
                room.is_some()
            );
        }
        // Upmix v2 keep path active (D-035): a time-offset (delay-panned) source makes
        // the classifier keep it; plus passthrough mode.
        for (mode, room) in [UpmixMode::Auto, UpmixMode::Passthrough]
            .into_iter()
            .flat_map(|m| rooms.iter().map(move |r| (m, *r)))
        {
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.upmix_params.mode = mode;
            c.room = room;
            let mut r = Renderer::new(set, FS, c).unwrap();
            let l = noise(b * 64 + 12, 7, 0.5);
            let rr: Vec<f32> = l[..b * 64].to_vec();
            let l: Vec<f32> = l[12..].to_vec();
            let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
            let blocks: Vec<[&[f32]; 2]> = (0..64)
                .map(|k| [&l[k * b..(k + 1) * b], &rr[k * b..(k + 1) * b]])
                .collect();
            ALLOCS.store(0, Ordering::SeqCst);
            ARMED.with(|a| a.set(true));
            for refs in &blocks {
                r.process(refs, &mut ol, &mut or);
            }
            let kept = r.upmixer().is_some_and(|u| u.keep_spectra().is_some());
            r.reset();
            ARMED.with(|a| a.set(false));
            let n = ALLOCS.load(Ordering::SeqCst);
            assert_eq!(n, 0, "upmix {mode:?} B={b}: {n} allocations");
            assert!(kept, "upmix {mode:?} B={b}: keep path was not exercised");
        }
        // layout = "auto" (D-250): stereo -> 5.1 -> 7.1 promotions with their crossfades,
        // exact-copy surrounds, a gap demotion, every guard path, reset.
        for room in rooms {
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.room = room;
            let p = hrtf_core::AutoParams {
                demote_quiet_s: 0.0,
                demote_gap_s: 4.0 * b as f64 / FS,
                ..Default::default()
            };
            let mut r = hrtf_core::AutoRenderer::new(set, FS, c, p).unwrap();
            let nb = 160;
            let mut x: Vec<Vec<f32>> = (0..8).map(|c| noise(b * nb, 50 + c as u64, 0.4)).collect();
            let (f0, f1) = (x[0].clone(), x[1].clone());
            x[4][..b * 20].copy_from_slice(&f0[..b * 20]); // RL == FL
            x[5][..b * 20].copy_from_slice(&f1[..b * 20]);
            x[2][..b * 20].fill(0.0);
            x[3][..b * 20].fill(0.0);
            x[6][..b * 60].fill(0.0);
            x[7][..b * 60].fill(0.0);
            for ch in x.iter_mut() {
                ch[b * 100..b * 130].fill(0.0); // gap: demote, then promote again
            }
            x[1][b * 30 + 1] = f32::NAN;
            x[7][b * 70 + 2] = f32::INFINITY;
            let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
            let big = vec![3.0e38f32; b];
            let huge: Vec<&[f32]> = (0..8).map(|_| &big[..]).collect();
            let blocks: Vec<Vec<&[f32]>> = (0..nb)
                .map(|k| x.iter().map(|c| &c[k * b..(k + 1) * b]).collect())
                .collect();
            ALLOCS.store(0, Ordering::SeqCst);
            ARMED.with(|a| a.set(true));
            for refs in &blocks {
                r.process(refs, &mut ol, &mut or);
            }
            let tr = r.transitions();
            r.set_no_streams(true);
            r.process(&blocks[0][..2], &mut ol, &mut or);
            r.process(&huge, &mut ol, &mut or);
            r.reset();
            ARMED.with(|a| a.set(false));
            let n = ALLOCS.load(Ordering::SeqCst);
            assert_eq!(n, 0, "auto room={} B={b}: {n} allocations", room.is_some());
            assert!(tr >= 5, "auto B={b}: only {tr} transitions exercised");
        }
    }
}
