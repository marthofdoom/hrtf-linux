//! D-140 COPY: `robust.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! M2 non-finite input, L1 denormals, L7 reset(): fixed and upmix paths.
mod common;
use common::*;
use hrtf_core::conv::Convolver;
use hrtf_core::{rt, Layout, RenderConfig, Renderer};

fn all_finite(x: &[f32]) -> bool {
    x.iter().all(|v| v.is_finite())
}

#[test]
fn nonfinite_input_is_zeroed_counted_and_does_not_poison_state() {
    let h = kemar();
    for (layout, upmix) in [
        (Layout::Stereo, false),
        (Layout::Stereo, true),
        (Layout::Surround71, false),
        (Layout::Mono, false),
    ] {
        let b = 128;
        let ch = layout.channels();
        let n = b * 200;
        let clean: Vec<Vec<f32>> = (0..ch).map(|c| noise(n, 9 + c as u64, 0.3)).collect();
        let mut dirty = clean.clone();
        let k = 40 * b + 5;
        dirty[0][k] = f32::NAN;
        dirty[ch - 1][k + 3] = f32::INFINITY;
        dirty[0][k + 7] = f32::NEG_INFINITY;
        let mut r = Renderer::new(h, FS, bank_cfg(layout, upmix, b)).unwrap();
        let faults = r.faults();
        let mut ol = vec![0.0f32; n];
        let mut or = vec![0.0f32; n];
        for blk in 0..n / b {
            let refs: Vec<&[f32]> = dirty.iter().map(|x| &x[blk * b..(blk + 1) * b]).collect();
            r.process(
                &refs,
                &mut ol[blk * b..(blk + 1) * b],
                &mut or[blk * b..(blk + 1) * b],
            );
        }
        assert!(
            all_finite(&ol) && all_finite(&or),
            "{} upmix={upmix}: non-finite output",
            layout.name()
        );
        let snap = faults.snapshot();
        assert_eq!(snap.nonfinite_input_blocks, 1, "{snap:?}");
        assert!(r.fault());
        // Same as rendering the clean input with those samples zeroed.
        let mut zeroed = clean.clone();
        zeroed[0][k] = 0.0;
        zeroed[ch - 1][k + 3] = 0.0;
        zeroed[0][k + 7] = 0.0;
        let mut r2 = Renderer::new(h, FS, bank_cfg(layout, upmix, b)).unwrap();
        let (zl, zr) = run(&mut r2, &zeroed);
        assert_eq!(ol, zl, "{} upmix={upmix}", layout.name());
        assert_eq!(or, zr);
        // reset clears counters and state.
        r.reset();
        assert!(!r.fault());
        assert_eq!(faults.snapshot().nonfinite_input_blocks, 0);
    }
}

/// Finite but huge input overflows f32 inside the FFTs: output must still be finite
/// (zeroed block, counted, state reset) and the renderer recovers.
#[test]
fn overflow_is_contained() {
    let h = kemar();
    for upmix in [false, true] {
        let b = 128;
        let mut r = Renderer::new(h, FS, bank_cfg(Layout::Stereo, upmix, b)).unwrap();
        let huge = vec![3.0e38f32; b];
        let mut ol = vec![0.0f32; b];
        let mut or = vec![0.0f32; b];
        r.process(&[&huge, &huge], &mut ol, &mut or);
        assert!(all_finite(&ol) && all_finite(&or));
        assert_eq!(r.faults().snapshot().nonfinite_output_blocks, 1);
        let x = noise(b * 50, 3, 0.3);
        let mut fresh = Renderer::new(h, FS, bank_cfg(Layout::Stereo, upmix, b)).unwrap();
        let (fl, _) = run(&mut fresh, &[x.clone(), x.clone()]);
        let mut yl = vec![0.0f32; x.len()];
        let mut yr = vec![0.0f32; x.len()];
        for k in 0..x.len() / b {
            let s = &x[k * b..(k + 1) * b];
            r.process(
                &[s, s],
                &mut yl[k * b..(k + 1) * b],
                &mut yr[k * b..(k + 1) * b],
            );
        }
        assert_eq!(
            yl, fl,
            "upmix={upmix}: state not fully reset after overflow"
        );
    }
}

/// reset(): after it, every engine renders bit-identically to a fresh one.
#[test]
fn reset_restores_fresh_state() {
    let h = kemar();
    let b = 64;
    let x = noise(b * 80, 5, 0.3);
    let y = noise(b * 80, 6, 0.3);
    for (layout, upmix) in [
        (Layout::Stereo, true),
        (Layout::Stereo, false),
        (Layout::Surround51, false),
    ] {
        let ch = layout.channels();
        let ins: Vec<Vec<f32>> = (0..ch)
            .map(|c| if c % 2 == 0 { x.clone() } else { y.clone() })
            .collect();
        let mut r = Renderer::new(h, FS, bank_cfg(layout, upmix, b)).unwrap();
        let _ = run(&mut r, &ins);
        r.process(&[&x[..1]], &mut vec![0.0; b], &mut vec![0.0; b]); // malformed -> fault
        assert!(r.fault());
        r.reset();
        assert!(!r.fault());
        let a = run(&mut r, &ins);
        let mut f = Renderer::new(h, FS, bank_cfg(layout, upmix, b)).unwrap();
        assert_eq!(a, run(&mut f, &ins), "{} upmix={upmix}", layout.name());
    }
    // Convolver alone.
    let m = h.set.nearest(0.0, 0.0);
    let ir = [h.set.ir(m, 0), h.set.ir(m, 1)];
    let mut c = Convolver::new(b, &[ir], &[1.0]).unwrap();
    let mut ol = vec![0.0; b];
    let mut or = vec![0.0; b];
    c.process(&[&x[..b]], &mut ol, &mut or);
    c.process(&[], &mut ol, &mut or);
    assert!(c.fault());
    c.reset();
    assert!(!c.fault());
    c.process(&[&x[..b]], &mut ol, &mut or);
    let mut c2 = Convolver::new(b, &[ir], &[1.0]).unwrap();
    let (mut pl, mut pr) = (vec![0.0; b], vec![0.0; b]);
    c2.process(&[&x[..b]], &mut pl, &mut pr);
    assert_eq!(ol, pl);
}

/// L1: subnormal input. With FTZ/DAZ (the documented RT-thread init) it reads as zero:
/// output is exactly 0. Without it, output must still be finite and tiny.
#[test]
fn denormal_input() {
    let h = kemar();
    let b = 128;
    let x: Vec<f32> = noise(b * 40, 7, 1.0).iter().map(|v| v * 1.0e-39).collect();
    assert!(x.iter().any(|v| v.is_subnormal()));
    for upmix in [false, true] {
        let mut r = Renderer::new(h, FS, bank_cfg(Layout::Stereo, upmix, b)).unwrap();
        let (ol, _) = run(&mut r, &[x.clone(), x.clone()]);
        assert!(ol.iter().all(|v| v.is_finite() && v.abs() < 1e-30));
        let st = rt::enable_ftz_daz();
        let mut r = Renderer::new(h, FS, bank_cfg(Layout::Stereo, upmix, b)).unwrap();
        let (ol, orr) = run(&mut r, &[x.clone(), x.clone()]);
        rt::restore(st);
        #[cfg(target_arch = "x86_64")]
        assert!(
            ol.iter().chain(&orr).all(|v| *v == 0.0),
            "upmix={upmix}: DAZ should zero subnormal input"
        );
    }
}

// ---- D-140: this file is a generated copy of `robust.rs` run with `upmix_synth = bank`
// (same gates). Regenerate with the snippet in evidence/edge-fix-progress.md.
#[allow(dead_code)]
fn bank_cfg(l: hrtf_core::Layout, upmix: bool, b: usize) -> hrtf_core::RenderConfig {
    let mut c = hrtf_core::RenderConfig::new(l, upmix, b);
    c.upmix_params.synth = hrtf_core::UpmixSynth::Bank;
    c
}
#[allow(dead_code)]
fn bank_nosplit(l: hrtf_core::Layout, upmix: bool, b: usize) -> hrtf_core::RenderConfig {
    let mut c = cfg_nosplit(l, upmix, b);
    c.upmix_params.synth = hrtf_core::UpmixSynth::Bank;
    c
}
