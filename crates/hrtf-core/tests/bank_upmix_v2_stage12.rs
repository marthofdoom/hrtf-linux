//! D-140 COPY: `upmix_v2_stage12.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! Upmix v2 Stage 1.2 (Opus re-review of Stage 1.1; D-080, D-081), at B = 64/128/256:
//! * hard-panned footsteps (az 80..90) over an uncorrelated bed are relocated from their
//!   first block (one-channel onset, D-080), with few keep-weight flips;
//! * lateral binaural footsteps (az 60/80/90) over the same beds stay kept (beds -20/-30
//!   dB; at -10 dB the known weak-direct-sound limit applies, unchanged);
//! * a continuing pan bed after louder kept binaural events is relocated again once its
//!   frames are provably real (D-081).
//!
//! Metric: the keep weight of each band weighted by the TARGET component's power in that
//! band and block (the classifier's own 2B frames, bins >= 250 Hz). Every assertion prints
//! the numbers it checks.
mod common;
use common::*;
use hrtf_core::conv::{BlockFft, Spectrum};
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};

const BLOCKS: [usize; 3] = [64, 128, 256];
const N: usize = 96000;
type St = [Vec<f32>; 2];

fn cfg(b: usize) -> RenderConfig {
    let mut c = bank_cfg(Layout::Stereo, true, b);
    c.upmix_params.mode = UpmixMode::Auto;
    c
}

/// Paul Kellet pink noise (the reviewer's harness generator).
fn pink(n: usize, seed: u64) -> Vec<f32> {
    let w = noise(n, seed, 1.0);
    let mut b = [0.0f64; 7];
    w.iter()
        .map(|&x| {
            let x = x as f64;
            b[0] = 0.99886 * b[0] + x * 0.0555179;
            b[1] = 0.99332 * b[1] + x * 0.0750759;
            b[2] = 0.96900 * b[2] + x * 0.1538520;
            b[3] = 0.86650 * b[3] + x * 0.3104856;
            b[4] = 0.55000 * b[4] + x * 0.5329522;
            b[5] = -0.7616 * b[5] - x * 0.0168980;
            let o = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + x * 0.5362;
            b[6] = x * 0.115926;
            (o * 0.11) as f32
        })
        .collect()
}

/// Footstep envelope: 1 ms attack, exponential decay (tau 25 ms), 100 ms long, every
/// 300 ms from 0.5 s.
fn steps_env(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            if i < 24000 {
                return 0.0;
            }
            let t = (i - 24000) % 14400;
            if t < 4800 {
                (t as f32 / 48.0).min(1.0) * (-(t as f32) / 1200.0).exp()
            } else {
                0.0
            }
        })
        .collect()
}

fn pan(x: &[f32], az: f64) -> St {
    let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
    [
        x.iter().map(|v| v * phi.cos() as f32).collect(),
        x.iter().map(|v| v * phi.sin() as f32).collect(),
    ]
}

/// Linear convolution with the KEMAR HRIR pair (DF-equalised, as a game delivers it).
fn binaural(x: &[f32], az: f64) -> St {
    let m = kemar().set.nearest(az, 0.0);
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let f = |e: usize| -> Vec<f32> {
        let y = hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0));
        y[..x.len()].iter().map(|v| *v as f32).collect()
    };
    [f(0), f(1)]
}

fn mul(a: &[f32], e: &[f32]) -> Vec<f32> {
    a.iter().zip(e).map(|(x, y)| x * y).collect()
}

fn mix(a: &St, b: &St, g: f32) -> St {
    let f = |i: usize| a[i].iter().zip(&b[i]).map(|(x, y)| x + g * y).collect();
    [f(0), f(1)]
}

fn pw2(s: &St) -> f64 {
    s.iter().flatten().map(|v| (*v as f64).powi(2)).sum::<f64>()
}

/// Per block: every band's keep weight.
fn weights(b: usize, s: &St) -> Vec<Vec<f32>> {
    let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    let mut w = Vec::new();
    for k in 0..s[0].len() / b {
        let (a, e) = (k * b, (k + 1) * b);
        r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
        w.push(
            r.upmixer()
                .unwrap()
                .estimates()
                .iter()
                .map(|e| e.w_keep)
                .collect(),
        );
    }
    assert!(!r.fault());
    w
}

/// Per block, per band: power of a stereo component in the upmixer's 2B frames.
fn band_power(b: usize, s: &St) -> Vec<Vec<f64>> {
    let r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
    let edges = r.upmixer().unwrap().band_edges().to_vec();
    let mut fft = BlockFft::new(b).unwrap();
    let mut sp = Spectrum::zeros(b + 1);
    let mut fr = [vec![0.0f32; 2 * b], vec![0.0f32; 2 * b]];
    let lo = (250.0 * 2.0 * b as f64 / FS).ceil() as usize;
    (0..s[0].len() / b)
        .map(|k| {
            let mut row = vec![0.0; edges.len() - 1];
            for c in 0..2 {
                fr[c].copy_within(b.., 0);
                fr[c][b..].copy_from_slice(&s[c][k * b..(k + 1) * b]);
                fft.forward(&fr[c], &mut sp);
                for (bi, v) in row.iter_mut().enumerate() {
                    for q in edges[bi].max(lo)..edges[bi + 1] {
                        *v += (sp.re[q] as f64).powi(2) + (sp.im[q] as f64).powi(2);
                    }
                }
            }
            row
        })
        .collect()
}

/// Target-power-weighted keep share from block `from`.
fn kept(w: &[Vec<f32>], p: &[Vec<f64>], from: usize) -> f64 {
    let (mut a, mut t) = (0.0, 0.0);
    for k in from..w.len().min(p.len()) {
        for (wv, pv) in w[k].iter().zip(&p[k]) {
            a += *wv as f64 * pv;
            t += pv;
        }
    }
    a / t.max(1e-30)
}

/// Crossings of w = 0.5, summed over bands, from block `from`.
fn flips(w: &[Vec<f32>], from: usize) -> usize {
    (0..w[0].len())
        .map(|bi| {
            w[from..]
                .windows(2)
                .filter(|p| (p[0][bi] > 0.5) != (p[1][bi] > 0.5))
                .count()
        })
        .sum()
}

/// Steps over an uncorrelated pink bed `dar` dB below the steps' (active) power.
fn over_bed(st: &St, env: &[f32], dar: f64, bed: &St) -> St {
    let act = env.iter().filter(|v| **v > 0.0).count() as f64;
    let pstep = pw2(st) * env.len() as f64 / act;
    mix(
        st,
        bed,
        (pstep / pw2(bed) / 10f64.powf(dar / 10.0)).sqrt() as f32,
    )
}

fn measure(b: usize, s: &St, target: &St) -> (f64, usize) {
    let from = 19200 / b; // 0.4 s: past the start-up
    let w = weights(b, s);
    (kept(&w, &band_power(b, target), from), flips(&w, from))
}

#[test]
fn hard_pan_steps_over_bed_relocated() {
    let (src, env) = (pink(N, 11), steps_env(N));
    let bed = [pink(N, 12), pink(N, 13)];
    for &b in &BLOCKS {
        let mut line = format!("B={b}:");
        for az in [80.0, 85.0, 88.0, 90.0, -90.0] {
            for dar in [30.0, 20.0, 10.0] {
                let st = pan(&mul(&src, &env), az);
                let (k, f) = measure(b, &over_bed(&st, &env, dar, &bed), &st);
                line += &format!(" az{az}/bed-{dar}: {k:.3} f{f}");
                assert!(k <= 0.05, "B={b} az {az} bed -{dar}: step kept {k:.3}");
                assert!(f <= 6, "B={b} az {az} bed -{dar}: {f} flips");
            }
        }
        println!("{line}");
    }
}

#[test]
fn lateral_binaural_steps_over_bed_kept() {
    let (src, env) = (pink(N, 21), steps_env(N));
    let bed = [pink(N, 22), pink(N, 23)];
    for &b in &BLOCKS {
        let mut line = format!("B={b}:");
        for az in [60.0, 80.0, 90.0, -90.0] {
            let st = binaural(&mul(&src, &env), az);
            for dar in [30.0, 20.0, 10.0] {
                let (k, f) = measure(b, &over_bed(&st, &env, dar, &bed), &st);
                line += &format!(" az{az}/bed-{dar}: {k:.3} f{f}");
                // Bed -10 dB: per-band DRR near 0 for this DF-equalised source, the known
                // weak-direct-sound limit (design §7 limit 5; Stage 1.1 measured 0.18-0.77
                // here, unchanged within 0.01 by D-080/D-081).
                let min = if dar > 15.0 { 0.9 } else { 0.15 };
                assert!(k >= min, "B={b} az {az} bed -{dar}: step kept {k:.3}");
            }
        }
        println!("{line}");
    }
}

/// Binaural footsteps at 120 deg over a continuous pan at -20 deg 10 dB below them: the
/// pan bed's kept share (Stage 1.1: 0.47/0.52/0.45 at B = 64/128/256 with this
/// DF-equalised source, 1.2: 0.28/0.32/0.35; D-081). The pan's share during the binaural
/// steps (a mixture) stays kept.
#[test]
fn pan_bed_after_binaural_events_relocated() {
    let env = steps_env(N);
    let st = binaural(&mul(&pink(N, 31), &env), 120.0);
    let pm = pan(&pink(N, 32), -20.0);
    let g = (pw2(&st) * 3.0 / pw2(&pm) / 10.0).sqrt() as f32;
    let s = mix(&st, &pm, g);
    let pmg = [
        pm[0].iter().map(|v| v * g).collect(),
        pm[1].iter().map(|v| v * g).collect(),
    ];
    for &b in &BLOCKS {
        let from = 19200 / b;
        let w = weights(b, &s);
        let kp = kept(&w, &band_power(b, &pmg), from);
        let kb = kept(&w, &band_power(b, &st), from);
        println!("B={b}: pan bed kept {kp:.3}, binaural steps kept {kb:.3}");
        assert!(kp <= 0.37, "B={b}: pan bed kept {kp:.3}");
        assert!(kb >= 0.45, "B={b}: binaural steps kept {kb:.3}");
    }
}

/// Short flip-count check: a hard pan step train and a steady pan over a bed do not
/// toggle the keep weight.
#[test]
fn keep_weight_flip_count() {
    let (src, env) = (pink(N, 41), steps_env(N));
    let bed = [pink(N, 42), pink(N, 43)];
    for &b in &BLOCKS {
        let st = pan(&mul(&src, &env), 90.0);
        let (_, f1) = measure(b, &over_bed(&st, &env, 20.0, &bed), &st);
        let steady = mix(&pan(&src, 85.0), &bed, 0.3);
        let (_, f2) = measure(b, &steady, &steady);
        println!("B={b}: flips pan90 steps/bed-20 {f1}, steady pan85 + bed {f2}");
        assert!(f1 <= 4 && f2 == 0, "B={b}: flips {f1} / {f2}");
    }
}

// ---- D-140: this file is a generated copy of `upmix_v2_stage12.rs` run with `upmix_synth = bank`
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
