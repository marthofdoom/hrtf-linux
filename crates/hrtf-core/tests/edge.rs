//! Block-edge artifact ("crackle") gate for the adaptive stereo upmix (D-140).
//! In-repo version of `tools/edge_probe.py`: a deterministic music-like stereo signal,
//! metric edge/inner(d2) = mean |second difference| at output block boundaries over the
//! mean elsewhere. 1.00 = no block-periodic discontinuity.

mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode, UpmixSynth};
use std::f64::consts::PI;

/// Deterministic music-like stereo (port of `tools/edge_probe.py`, shorter): detuned wide
/// pads, centre bass, a slowly auto-panned gated lead, hard-left percussion every 250 ms,
/// decorrelated red-ish noise bed. Peak 0.5.
pub fn music(secs: f64) -> [Vec<f32>; 2] {
    let n = (FS * secs) as usize;
    let mut rng = 0x1234_5678_9abc_def1u64;
    let mut uni = move || {
        rng ^= rng >> 12;
        rng ^= rng << 25;
        rng ^= rng >> 27;
        (rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut l = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];
    // `i` also feeds the time value, so an index loop is the clearest form for this probe signal.
    #[allow(clippy::needless_range_loop)]
    let mut harm = |out: &mut [Vec<f64>; 2], f0: f64, k: usize, gain: [f64; 2], fm: bool| {
        for h in 1..=k {
            let ph = uni() * 2.0 * PI;
            let a = 0.85f64.powi(h as i32);
            for i in 0..n {
                let t = i as f64 / FS;
                let f = if fm {
                    f0 * (1.0 + 0.02 * (2.0 * PI * 0.5 * t).sin())
                } else {
                    f0
                };
                // Phase of a slowly FM'd tone: integrate approximately (fine for a probe).
                let v = a * (2.0 * PI * f * h as f64 * t + ph).sin();
                out[0][i] += gain[0] * v;
                out[1][i] += gain[1] * v;
            }
        }
    };
    let mut pads = [vec![0.0; n], vec![0.0; n]];
    for f in [220.0, 277.2, 330.0] {
        harm(&mut pads, f, 8, [0.12, 0.0], false);
        harm(&mut pads, f * 1.003, 8, [0.0, 0.12], false);
    }
    let mut bass = [vec![0.0; n], vec![0.0; n]];
    harm(&mut bass, 55.0, 6, [0.18, 0.18], false);
    let mut lead = [vec![0.0; n], vec![0.0; n]];
    harm(&mut lead, 440.0, 10, [0.125, 0.125], true);
    let mut s = [0.0f64; 2];
    for i in 0..n {
        let t = i as f64 / FS;
        let gate = if (2.0 * PI * 0.3 * t).sin() > -0.3 {
            1.0
        } else {
            0.0
        };
        let pos = 0.5 + 0.45 * (2.0 * PI * 0.1 * t).sin();
        let g = gate * 2.0;
        l[i] = pads[0][i] + bass[0][i] + lead[0][i] * (1.0 - pos) * g;
        r[i] = pads[1][i] + bass[1][i] + lead[1][i] * pos * g;
        for (c, sv) in s.iter_mut().enumerate() {
            *sv = 0.9 * *sv + (uni() * 2.0 - 1.0) * 0.26;
            if c == 0 {
                l[i] += *sv * 0.15;
            } else {
                r[i] += *sv * 0.15;
            }
        }
    }
    let hop = (FS / 4.0) as usize;
    let len = (FS / 12.0) as usize;
    for k in (0..n).step_by(hop) {
        for j in 0..len.min(n - k) {
            let v = (uni() * 2.0 - 1.0) * 1.7 * (-(j as f64) / (FS * 0.01)).exp() * 0.8;
            l[k + j] += v * 0.9;
            r[k + j] += v * 0.1;
        }
    }
    let m = l.iter().chain(&r).fold(0.0f64, |a, v| a.max(v.abs()));
    [l, r].map(|c| c.iter().map(|v| (v / m * 0.5) as f32).collect())
}

/// edge/inner(d2) of one ear, skipping the first second; block-boundary samples are the
/// two second differences straddling each boundary (as in `tools/edge_probe.py`).
pub fn edge_ratio(y: &[f32], b: usize) -> f64 {
    let s = FS as usize;
    let (mut e, mut ne, mut o, mut no) = (0.0f64, 0usize, 0.0f64, 0usize);
    for i in s..y.len() - 2 {
        let d2 = (y[i + 2] as f64 - 2.0 * y[i + 1] as f64 + y[i] as f64).abs();
        if (i % b) < 2 {
            e += d2;
            ne += 1;
        } else {
            o += d2;
            no += 1;
        }
    }
    (e / ne as f64) / (o / no as f64)
}

fn render(mode: Option<UpmixMode>, b: usize, x: &[Vec<f32>; 2]) -> (Vec<f32>, Vec<f32>) {
    render_s(mode, UpmixSynth::Bin, b, x)
}

fn render_s(
    mode: Option<UpmixMode>,
    synth: UpmixSynth,
    b: usize,
    x: &[Vec<f32>; 2],
) -> (Vec<f32>, Vec<f32>) {
    let mut cfg = RenderConfig::new(Layout::Stereo, mode.is_some(), b);
    if let Some(m) = mode {
        cfg.upmix_params.mode = m;
    }
    cfg.upmix_params.synth = synth;
    let mut r = Renderer::new(kemar(), FS, cfg).unwrap();
    let n = x[0].len() / b * b;
    run(&mut r, &[x[0][..n].to_vec(), x[1][..n].to_vec()])
}

#[test]
#[ignore]
fn edge_table() {
    let (mx, fx) = (music(6.0), flick());
    for b in [64usize, 128, 256] {
        for (name, m, sy) in [
            ("relocate", Some(UpmixMode::Relocate), UpmixSynth::Bin),
            ("auto", Some(UpmixMode::Auto), UpmixSynth::Bin),
            ("rel/bank", Some(UpmixMode::Relocate), UpmixSynth::Bank),
            ("auto/bank", Some(UpmixMode::Auto), UpmixSynth::Bank),
            ("off", None, UpmixSynth::Bin),
        ] {
            for (sig, x) in [("music", &mx), ("flick", &fx)] {
                let (l, r) = render_s(m, sy, b, x);
                println!(
                    "B={b} {name:9} {sig}: edge L {:.3} R {:.3}, straddle L {:.3} R {:.3}",
                    edge_ratio(&l, b),
                    edge_ratio(&r, b),
                    straddle_ratio(&l, b),
                    straddle_ratio(&r, b)
                );
            }
        }
    }
}

#[test]
#[ignore]
fn edge_profile() {
    let x = music(6.0);
    let b = 128;
    for (name, m) in [("relocate", Some(UpmixMode::Relocate)), ("off", None)] {
        let (l, _) = render(m, b, &x);
        let mut p = vec![0.0f64; b];
        let s = FS as usize;
        for i in s..l.len() - 2 {
            p[i % b] += (l[i + 2] as f64 - 2.0 * l[i + 1] as f64 + l[i] as f64).abs();
        }
        let mut srt = p.clone();
        srt.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = srt[b / 2];
        let v: Vec<String> = p.iter().map(|v| format!("{:.2}", v / med)).collect();
        println!("{name}: {}", v.join(" "));
    }
}

/// Boundary-straddling variant: second differences touching the block boundary
/// (positions B-2, B-1, 0, 1), over the rest. `edge_ratio` (the `tools/edge_probe.py`
/// metric) only sees positions 0..3, i.e. the first samples of each block.
pub fn straddle_ratio(y: &[f32], b: usize) -> f64 {
    let s = FS as usize;
    let (mut e, mut ne, mut o, mut no) = (0.0f64, 0usize, 0.0f64, 0usize);
    for i in s..y.len() - 2 {
        let d2 = (y[i + 2] as f64 - 2.0 * y[i + 1] as f64 + y[i] as f64).abs();
        let p = i % b;
        if p < 2 || p >= b - 2 {
            e += d2;
            ne += 1;
        } else {
            o += d2;
            no += 1;
        }
    }
    (e / ne as f64) / (o / no as f64)
}

/// Fast-pan flick: a harmonic tone plus a red-noise layer, constant-power panned hard left
/// -> hard right in 100 ms (smoothstep), held 400 ms, back again; 5 s.
pub fn flick() -> [Vec<f32>; 2] {
    let n = (FS * 5.0) as usize;
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut red = 0.0f64;
    let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
    let per = (FS * 0.5) as usize;
    let mv = (FS * 0.1) as usize;
    for i in 0..n {
        let t = i as f64 / FS;
        let mut v: f64 = (1..=10)
            .map(|h| 0.8f64.powi(h) * (2.0 * PI * 220.0 * h as f64 * t + h as f64).sin())
            .sum();
        rng ^= rng >> 12;
        rng ^= rng << 25;
        rng ^= rng >> 27;
        let u = (rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64;
        red = 0.95 * red + (u * 2.0 - 1.0) * 0.3;
        v = 0.15 * (v + red);
        let k = i % per;
        let leg = (i / per) % 2;
        let m = (k as f64 / mv as f64).min(1.0);
        let m = m * m * (3.0 - 2.0 * m);
        let pos = if leg == 0 { m } else { 1.0 - m };
        let phi = pos * std::f64::consts::FRAC_PI_2;
        l[i] = (v * phi.cos()) as f32;
        r[i] = (v * phi.sin()) as f32;
    }
    [l, r]
}

/// Block-edge gate (D-140): the adaptive upmix (auto and relocate) adds no block-periodic
/// discontinuity on music-like content or a fast pan. Before D-140 (per-bin gains in the
/// 2B overlap-save frame): music 3.7-9.6, flick see evidence/edge-fix-progress.md; upmix
/// off ~1.0. Gate 1.15 on both metrics, both ears.
/// Runs against `upmix_synth = bank` (D-140). The default `bin` synthesis FAILS it by design
/// (3.7-9.6 music, 1.6-3.0 flick; see `edge_table`): it is the documented crackle.
#[test]
fn block_edge_gate() {
    let mx = music(4.0);
    let fx = flick();
    let mut worst = 0.0f64;
    for b in [64usize, 128, 256] {
        for (name, m) in [("relocate", UpmixMode::Relocate), ("auto", UpmixMode::Auto)] {
            for (sig, x) in [("music", &mx), ("flick", &fx)] {
                let (l, r) = render_s(Some(m), UpmixSynth::Bank, b, x);
                let v = [
                    edge_ratio(&l, b),
                    edge_ratio(&r, b),
                    straddle_ratio(&l, b),
                    straddle_ratio(&r, b),
                ];
                println!(
                    "B={b} {name:8} {sig}: edge L {:.3} R {:.3}, straddle L {:.3} R {:.3}",
                    v[0], v[1], v[2], v[3]
                );
                for x in v {
                    worst = worst.max(x);
                    assert!(x <= 1.15, "B={b} {name} {sig}: block-edge ratio {x:.3}");
                }
            }
        }
    }
    println!("worst {worst:.3}");
}
