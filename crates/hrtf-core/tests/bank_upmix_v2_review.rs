//! D-140 COPY: `upmix_v2_review.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! Upmix v2 Stage 1.1 (Opus review of Stage 1, findings 1-5; D-070..D-073), at B = 64/128/256:
//! * binaural bursts after silence and after a pan are kept from their first block (finding 1);
//! * binaural + its own decorrelated reverb stays kept down to DRR 0 dB (finding 2);
//! * band-disjoint binaural/pan mixtures: pan bands stay relocated, binaural bands kept (3);
//! * the keep weight never steps by > 0.2 outside onsets, and steady partial weights are rare
//!   (4, 5).
//!
//! Every assertion prints the numbers it checks. Mirrors `tools/make_game_stereo_signals.py`
//! class 7 (location gate) with the classifier's own weights as the metric.
mod common;
use common::*;
use hrtf_core::levels::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};

const BLOCKS: [usize; 3] = [64, 128, 256];

fn auto(b: usize) -> Renderer {
    let mut c = bank_cfg(Layout::Stereo, true, b);
    c.upmix_params.mode = UpmixMode::Auto;
    Renderer::new(kemar(), FS, c).unwrap()
}

/// Linear convolution with the KEMAR HRIR pair (DF-equalised, as a game delivers it).
fn binaural(x: &[f32], az: f64) -> [Vec<f32>; 2] {
    let m = kemar().set.nearest(az, 0.0);
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let f = |e: usize| -> Vec<f32> {
        let y = hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0));
        y[..x.len()].iter().map(|v| *v as f32).collect()
    };
    [f(0), f(1)]
}

fn pan(x: &[f32], az: f64) -> [Vec<f32>; 2] {
    let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
    [
        x.iter().map(|v| v * phi.cos() as f32).collect(),
        x.iter().map(|v| v * phi.sin() as f32).collect(),
    ]
}

fn mix(a: &[Vec<f32>; 2], b: &[Vec<f32>; 2], g: f32) -> [Vec<f32>; 2] {
    let f = |i: usize| a[i].iter().zip(&b[i]).map(|(x, y)| x + g * y).collect();
    [f(0), f(1)]
}

fn pw(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>()
}

/// Per block: (w_keep, onset share) of every band.
struct Trace {
    w: Vec<Vec<f32>>,
    on: Vec<Vec<f32>>,
}

fn trace(b: usize, s: &[Vec<f32>; 2]) -> Trace {
    let mut r = auto(b);
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    let (mut w, mut on) = (Vec::new(), Vec::new());
    for k in 0..s[0].len() / b {
        r.process(
            &[&s[0][k * b..(k + 1) * b], &s[1][k * b..(k + 1) * b]],
            &mut ol,
            &mut or,
        );
        let e = r.upmixer().unwrap().estimates();
        w.push(e.iter().map(|e| e.w_keep).collect());
        on.push(e.iter().map(|e| e.k_on).collect());
    }
    assert!(!r.fault());
    Trace { w, on }
}

/// Source-energy-weighted mean keep weight (band mean) over blocks `from..`.
fn kept(t: &Trace, src: &[Vec<f32>; 2], b: usize, from: usize) -> f64 {
    let (mut num, mut den) = (0.0, 0.0);
    for k in from..t.w.len() {
        let e = pw(&src[0][k * b..(k + 1) * b]) + pw(&src[1][k * b..(k + 1) * b]);
        num += e * t.w[k].iter().map(|v| *v as f64).sum::<f64>() / t.w[k].len() as f64;
        den += e;
    }
    num / den.max(1e-300)
}

/// Steps |Δw| > 0.2 in bands whose onset share is 0 (a steady sound must not jump).
fn steady_jumps(t: &Trace, from: usize) -> usize {
    (from.max(1)..t.w.len())
        .map(|k| {
            (0..t.w[k].len())
                .filter(|&i| t.on[k][i] == 0.0 && (t.w[k][i] - t.w[k - 1][i]).abs() > 0.2)
                .count()
        })
        .sum()
}

/// Share of (block, band) cells with 0.1 < w < 0.9 (a partial split is a comb).
fn partial(t: &Trace, from: usize) -> f64 {
    let c = t.w[from..].iter().flatten();
    let n = c.clone().count().max(1);
    c.filter(|w| **w > 0.1 && **w < 0.9).count() as f64 / n as f64
}

/// Decaying noise burst (footstep-like), 4800 samples.
fn burst(seed: u64) -> Vec<f32> {
    noise(4800, seed, 0.5)
        .iter()
        .enumerate()
        .map(|(t, v)| v * (-(t as f32) / 600.0).exp())
        .collect()
}

#[test]
fn binaural_bursts_kept_from_their_onset() {
    let n = 48000;
    let bb = binaural(&burst(5), -120.0);
    let pb = pan(&burst(6), 30.0);
    for &b in &BLOCKS {
        for after_pan in [false, true] {
            let mut s = [vec![0.0f32; n], vec![0.0f32; n]];
            let mut src = [vec![0.0f32; n], vec![0.0f32; n]];
            let (tp, t0) = (4837usize, 24037usize); // not block aligned
            for i in 0..4800 {
                if after_pan {
                    s[0][tp + i] += pb[0][i];
                    s[1][tp + i] += pb[1][i];
                }
                for c in 0..2 {
                    s[c][t0 + i] += bb[c][i];
                    src[c][t0 + i] = bb[c][i];
                }
            }
            let t = trace(b, &s);
            let rel = 1.0 - kept(&t, &src, b, 0);
            let pan_w = t.w[tp / b..(tp + 4800) / b]
                .iter()
                .flatten()
                .fold(0.0f32, |m, w| m.max(*w));
            let sj = steady_jumps(&t, 0);
            println!(
                "B={b} after_pan {after_pan}: binaural burst energy relocated {:.1} %, pan burst max w {pan_w}, steady jumps {sj}",
                100.0 * rel
            );
            assert!(rel <= 0.10, "binaural burst relocated {:.1} %", 100.0 * rel);
            assert_eq!(pan_w, 0.0, "panned burst must stay relocated");
            assert_eq!(sj, 0);
        }
    }
}

#[test]
fn binaural_plus_reverb_drr_sweep() {
    let n = 96000;
    let x = periodic(Shape::pink(), n, FS, 3, 0.1);
    let bin = binaural(&x, 60.0);
    // Its own decorrelated stereo reverb: x through two independent exponentially decaying
    // noise tails (T60 0.6 s, 8 ms pre-delay).
    let tail = |seed: u64| -> Vec<f64> {
        noise(28800, seed, 1.0)
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if i < 384 {
                    0.0
                } else {
                    *v as f64 * (-6.9 * i as f64 / (0.6 * FS)).exp()
                }
            })
            .collect()
    };
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let rv: [Vec<f32>; 2] = [tail(31), tail(32)].map(|h| {
        hrtf_core::conv::convolve_f64(&xd, &h)[..n]
            .iter()
            .map(|v| *v as f32)
            .collect()
    });
    let (pb, pr) = (pw(&bin[0]) + pw(&bin[1]), pw(&rv[0]) + pw(&rv[1]));
    for &b in &BLOCKS {
        let mut line = format!("B={b}:");
        for drr in [10.0f64, 5.0, 0.0, -5.0, -10.0] {
            let g = (pb / pr / 10f64.powf(drr / 10.0)).sqrt() as f32;
            let s = mix(&bin, &rv, g);
            let t = trace(b, &s);
            let h0 = 8192 / b;
            let k = kept(&t, &bin, b, h0);
            let sj = steady_jumps(&t, h0);
            line += &format!("  DRR {drr:+}: kept {k:.2} jumps {sj}");
            if drr >= 0.0 {
                assert!(k >= 0.8, "B={b} DRR {drr}: kept {k:.2}");
            }
            assert_eq!(sj, 0);
        }
        println!("{line}");
    }
}

#[test]
fn band_disjoint_mixtures_do_not_spread() {
    let n = 96000;
    // Windowed-sinc low-pass at 2 kHz (1023 taps) and its delayed complement.
    let m = 1023usize;
    let fc = 2000.0 / FS;
    let h: Vec<f64> = (0..m)
        .map(|i| {
            let t = i as f64 - (m / 2) as f64;
            let s = if t == 0.0 {
                2.0 * fc
            } else {
                (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t)
            };
            let a = 2.0 * std::f64::consts::PI * i as f64 / (m - 1) as f64;
            s * (0.42 - 0.5 * a.cos() + 0.08 * (2.0 * a).cos())
        })
        .collect();
    let split = |x: &[f32]| -> (Vec<f32>, Vec<f32>) {
        let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
        let lo: Vec<f32> = hrtf_core::conv::convolve_f64(&xd, &h)[..x.len()]
            .iter()
            .map(|v| *v as f32)
            .collect();
        let hi = (0..x.len())
            .map(|i| if i >= m / 2 { x[i - m / 2] } else { 0.0 } - lo[i])
            .collect();
        (lo, hi)
    };
    let (xl, xh) = split(&periodic(Shape::pink(), n, FS, 3, 0.1));
    let (yl, yh) = split(&periodic(Shape::pink(), n, FS, 8, 0.1));
    for &b in &BLOCKS {
        let edges: Vec<f64> = auto(b)
            .upmixer()
            .unwrap()
            .band_edges()
            .iter()
            .map(|e| *e as f64 * FS / (2.0 * b as f64))
            .collect();
        for bin_low in [true, false] {
            let (bs, ps) = if bin_low { (&xl, &yh) } else { (&xh, &yl) };
            let s = mix(&binaural(bs, 135.0), &pan(ps, -30.0), 1.0);
            let t = trace(b, &s);
            let h0 = 8192 / b;
            let nb = t.w[0].len();
            let mean = |i: usize| {
                t.w[h0..].iter().map(|w| w[i] as f64).sum::<f64>() / (t.w.len() - h0) as f64
            };
            let per: Vec<f64> = (0..nb).map(mean).collect();
            // Bands entirely on one side of 2 kHz (the straddling band is a true mixture).
            let (mut kb, mut kp) = (Vec::new(), Vec::new());
            for i in 0..nb {
                let (below, above) = (edges[i + 1] <= 2000.0, edges[i] >= 2000.0);
                if (below && bin_low) || (above && !bin_low) {
                    kb.push(per[i]);
                } else if below || above {
                    kp.push(per[i]);
                }
            }
            let sj = steady_jumps(&t, h0);
            let pt = partial(&t, h0);
            println!(
                "B={b} binaural {}: per-band keep {per:.2?}, partial {pt:.3}, steady jumps {sj}",
                if bin_low { "<2k" } else { ">2k" }
            );
            // B = 64: 2B = 128-sample frames are much shorter than the 821-tap HRIR, so a
            // single binaural source's per-frame coherence above 5 kHz drops to ~0.6, inside
            // the mixture veto (D-070 limit): one band may stay relocated there.
            let low = kb.iter().filter(|v| **v < 0.95).count();
            assert!(low <= usize::from(b == 64), "binaural bands {kb:.2?}");
            assert!(kp.iter().all(|v| *v <= 0.05), "pan bands {kp:.2?}");
            assert_eq!(sj, 0);
            assert!(pt <= 0.05);
        }
    }
}

/// Steady content of every kind: no step > 0.2 outside onsets, partial weights rare.
#[test]
fn keep_weight_has_no_steady_jumps() {
    let n = 96000;
    let x = periodic(Shape::pink(), n, FS, 3, 0.1);
    let y = periodic(Shape::pink(), n, FS, 8, 0.1);
    let z = periodic(Shape::pink(), n, FS, 9, 0.1);
    let cases: Vec<(&str, [Vec<f32>; 2])> = vec![
        ("binaural 60", binaural(&x, 60.0)),
        (
            "binaural 150 + bed DRR 0",
            mix(&binaural(&x, 150.0), &[y.clone(), z.clone()], 0.7),
        ),
        ("pan 30", pan(&x, 30.0)),
        (
            "pan 30 + bed DAR 0",
            mix(&pan(&x, 30.0), &[y.clone(), z.clone()], 0.707),
        ),
        ("uncorrelated", [x.clone(), y.clone()]),
    ];
    for &b in &BLOCKS {
        for (nm, s) in &cases {
            let t = trace(b, s);
            let h0 = 8192 / b;
            let (sj, pt) = (steady_jumps(&t, h0), partial(&t, h0));
            let wm = t.w[h0..].iter().flatten().map(|v| *v as f64).sum::<f64>()
                / ((t.w.len() - h0) * t.w[0].len()) as f64;
            println!("B={b} {nm:26}: mean w {wm:.3}, partial {pt:.3}, steady jumps {sj}");
            assert_eq!(sj, 0);
            assert!(pt <= 0.05, "partial share {pt:.3}");
            if nm.starts_with("pan") || nm.starts_with("uncorr") {
                assert!(wm <= 0.01, "mean w {wm:.3}");
            }
        }
    }
}

// ---- D-140: this file is a generated copy of `upmix_v2_review.rs` run with `upmix_synth = bank`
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
