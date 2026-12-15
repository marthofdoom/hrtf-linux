//! Block-edge artifact ("crackle") gate for the adaptive stereo upmix (D-140).
//! In-repo version of `tools/edge_probe.py`: a deterministic music-like stereo signal,
//! metric edge/inner(d2) = mean |second difference| at output block boundaries over the
//! mean elsewhere. 1.00 = no block-periodic discontinuity.

mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode, UpmixParams, UpmixSynth};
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

/// Zero-phase in-band low-pass (D-201): 20 kHz, 401-tap Blackman-windowed sinc (stop band
/// from ~20.6 kHz). Most of the full-band d2 of the per-bin synthesis is ultrasonic junction
/// energy (> 20 kHz, where a 44.1 kHz HRIR set has no content); this keeps the audible part.
/// The first and last 200 samples are zero (outside the metrics' windows).
pub fn lowpass_20k(y: &[f32]) -> Vec<f32> {
    const N: usize = 200;
    let wc = 20_000.0 / FS;
    let h: Vec<f64> = (0..=2 * N)
        .map(|i| {
            let x = i as f64 - N as f64;
            let s = if i == N {
                2.0 * wc
            } else {
                (2.0 * PI * wc * x).sin() / (PI * x)
            };
            let a = PI * x / N as f64;
            s * (0.42 + 0.5 * a.cos() + 0.08 * (2.0 * a).cos())
        })
        .collect();
    let mut o = vec![0.0f32; y.len()];
    for i in N..y.len().saturating_sub(N) {
        let w = &y[i - N..=i + N];
        o[i] = w.iter().zip(&h).map(|(a, b)| *a as f64 * b).sum::<f64>() as f32;
    }
    o
}

/// edge/inner(d2) of one ear, skipping the first second; block-boundary samples are the
/// two second differences straddling each boundary (as in `tools/edge_probe.py`).
pub fn edge_ratio(y: &[f32], b: usize) -> f64 {
    let s = FS as usize;
    let (mut e, mut ne, mut o, mut no) = (0.0f64, 0usize, 0.0f64, 0usize);
    for i in s..y.len() - 202 {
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
    render_j(mode, synth, true, b, x)
}

/// As `render_s`, with the junction match (D-202, `xfade` only) on or off.
fn render_j(
    mode: Option<UpmixMode>,
    synth: UpmixSynth,
    jm: bool,
    b: usize,
    x: &[Vec<f32>; 2],
) -> (Vec<f32>, Vec<f32>) {
    let mut cfg = RenderConfig::new(Layout::Stereo, mode.is_some(), b);
    if let Some(m) = mode {
        cfg.upmix_params.mode = m;
    }
    cfg.upmix_params.synth = synth;
    cfg.upmix_params.junction_match = jm;
    let mut r = Renderer::new(kemar(), FS, cfg).unwrap();
    let n = x[0].len() / b * b;
    run(&mut r, &[x[0][..n].to_vec(), x[1][..n].to_vec()])
}

#[test]
#[ignore]
fn edge_table() {
    let (mx, fx) = (music(6.0), flick());
    for b in [64usize, 128, 256] {
        for (name, m, sy, jm) in [
            ("rel/bin", Some(UpmixMode::Relocate), UpmixSynth::Bin, false),
            ("auto/bin", Some(UpmixMode::Auto), UpmixSynth::Bin, false),
            (
                "rel/bank",
                Some(UpmixMode::Relocate),
                UpmixSynth::Bank,
                false,
            ),
            ("auto/bank", Some(UpmixMode::Auto), UpmixSynth::Bank, false),
            (
                "rel/xf-nojm",
                Some(UpmixMode::Relocate),
                UpmixSynth::Xfade,
                false,
            ),
            (
                "auto/xf-nojm",
                Some(UpmixMode::Auto),
                UpmixSynth::Xfade,
                false,
            ),
            (
                "rel/xfade",
                Some(UpmixMode::Relocate),
                UpmixSynth::Xfade,
                true,
            ),
            ("auto/xfade", Some(UpmixMode::Auto), UpmixSynth::Xfade, true),
            ("off", None, UpmixSynth::Bin, false),
        ] {
            for (sig, x) in [("music", &mx), ("flick", &fx)] {
                let (l, r) = render_j(m, sy, jm, b, x);
                let (fl, fr) = (lowpass_20k(&l), lowpass_20k(&r));
                println!(
                    "B={b} {name:12} {sig}: edge L {:.3} R {:.3}, straddle L {:.3} R {:.3} | <20k edge L {:.3} R {:.3}, straddle L {:.3} R {:.3}",
                    edge_ratio(&l, b),
                    edge_ratio(&r, b),
                    straddle_ratio(&l, b),
                    straddle_ratio(&r, b),
                    edge_ratio(&fl, b),
                    edge_ratio(&fr, b),
                    straddle_ratio(&fl, b),
                    straddle_ratio(&fr, b)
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
    for i in s..y.len() - 202 {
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

/// Power per band of `x` (FFT over the whole slice): bands split at `edges` (Hz, ascending),
/// `edges.len() + 1` values.
fn band_pow(x: &[f32], edges: &[f64]) -> Vec<f64> {
    let n = x.len();
    let mut p = realfft::RealFftPlanner::<f64>::new();
    let f = p.plan_fft_forward(n);
    let mut t: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let mut c = f.make_output_vec();
    f.process(&mut t, &mut c).unwrap();
    let mut o = vec![0.0; edges.len() + 1];
    for (k, v) in c.iter().enumerate() {
        let hz = k as f64 * FS / n as f64;
        let i = edges.iter().position(|e| hz < *e).unwrap_or(edges.len());
        o[i] += v.norm_sqr();
    }
    o
}

/// D-200: the default adaptive-upmix synthesis is `xfade` with the junction match on.
#[test]
fn xfade_is_default() {
    let p = UpmixParams::default();
    assert_eq!(p.synth, UpmixSynth::Xfade);
    assert!(p.junction_match);
}

/// Block-edge gate of the DEFAULT synthesis (`xfade` + junction match, D-200..D-202), music +
/// flick, auto + relocate, both ears, edge + straddle. In-band metric (after the 20 kHz
/// low-pass, D-201): <= 1.15 at B = 128 / 256, <= 1.20 at B = 64 (measured worst 1.17 / 1.05 /
/// 1.08; shipped `bin` 2.97 / 2.37 / 2.87). Full band (regression guard; the rest is mostly
/// ultrasonic, > 20 kHz): <= 2.5 / 1.35 / 1.35 (measured 2.22 / 1.22 / 1.19; `bin` 8.6 / 7.5 / 9.6).
#[test]
fn block_edge_gate_default() {
    let mx = music(4.0);
    let fx = flick();
    let mut worst = [(0.0f64, 0.0f64); 3];
    for (bi, b) in [64usize, 128, 256].into_iter().enumerate() {
        let (g_in, g_full) = if b == 64 { (1.20, 2.5) } else { (1.15, 1.35) };
        for (name, m) in [("relocate", UpmixMode::Relocate), ("auto", UpmixMode::Auto)] {
            for (sig, x) in [("music", &mx), ("flick", &fx)] {
                let mut cfg = RenderConfig::new(Layout::Stereo, true, b);
                cfg.upmix_params.mode = m;
                let mut r = Renderer::new(kemar(), FS, cfg).unwrap();
                let n = x[0].len() / b * b;
                let (l, rr) = run(&mut r, &[x[0][..n].to_vec(), x[1][..n].to_vec()]);
                for (ear, y) in [("L", &l), ("R", &rr)] {
                    let f = lowpass_20k(y);
                    let vi = edge_ratio(&f, b).max(straddle_ratio(&f, b));
                    let vf = edge_ratio(y, b).max(straddle_ratio(y, b));
                    println!("B={b} {name:8} {sig} {ear}: in-band {vi:.3} full {vf:.3}");
                    worst[bi].0 = worst[bi].0.max(vi);
                    worst[bi].1 = worst[bi].1.max(vf);
                    assert!(
                        vi <= g_in,
                        "B={b} {name} {sig} {ear}: in-band {vi:.3} > {g_in}"
                    );
                    assert!(
                        vf <= g_full,
                        "B={b} {name} {sig} {ear}: full band {vf:.3} > {g_full}"
                    );
                }
            }
        }
    }
    println!("worst (in-band, full) at B=64/128/256: {worst:.3?}");
}

/// The junction match (D-202) only removes junction energy (the edge metric alone accepts
/// broken splices, evidence/crackle2-progress.md): against the same `xfade` render without it,
/// music + flick, auto + relocate, B = 64 / 128 / 256, both ears: every band below 8 kHz keeps
/// its level within 0.02 dB and the difference there stays <= -24 dB re the band (measured
/// 0.008 dB, -25.9 dB: B = 64 music, 2-8 kHz); no band above gains more than 0.02 dB (the
/// splice removes, never adds; measured 0.000).
#[test]
fn junction_match_only_removes_junction_energy() {
    let mx = music(4.0);
    let fx = flick();
    let edges = [200.0, 2000.0, 8000.0, 16000.0, 20000.0];
    let (mut wl, mut wd, mut wg) = (0.0f64, -999.0f64, -999.0f64);
    for b in [64usize, 128, 256] {
        for (name, m) in [("relocate", UpmixMode::Relocate), ("auto", UpmixMode::Auto)] {
            for (sig, x) in [("music", &mx), ("flick", &fx)] {
                let (l0, r0) = render_j(Some(m), UpmixSynth::Xfade, false, b, x);
                let (l1, r1) = render_j(Some(m), UpmixSynth::Xfade, true, b, x);
                for (ear, y, y0) in [("L", &l1, &l0), ("R", &r1, &r0)] {
                    let s = FS as usize;
                    let d: Vec<f32> = y[s..].iter().zip(&y0[s..]).map(|(a, c)| a - c).collect();
                    let (pd, p0, p1) = (
                        band_pow(&d, &edges),
                        band_pow(&y0[s..], &edges),
                        band_pow(&y[s..], &edges),
                    );
                    let lv: Vec<f64> = p1
                        .iter()
                        .zip(&p0)
                        .map(|(a, c)| 10.0 * (a / c).log10())
                        .collect();
                    let dv: Vec<f64> = pd
                        .iter()
                        .zip(&p0)
                        .map(|(a, c)| 10.0 * (a / c).log10())
                        .collect();
                    println!(
                        "B={b} {name:8} {sig} {ear}: level change {:+.3?} dB, diff {:.1?} dB re band (<200, <2k, <8k, <16k, <20k, >20k)",
                        lv, dv
                    );
                    for i in 0..3 {
                        wl = wl.max(lv[i].abs());
                        wd = wd.max(dv[i]);
                        assert!(
                            lv[i].abs() <= 0.02,
                            "B={b} {name} {sig} {ear} band {i}: {:+.3} dB",
                            lv[i]
                        );
                        assert!(
                            dv[i] <= -24.0,
                            "B={b} {name} {sig} {ear} band {i}: diff {:.1} dB",
                            dv[i]
                        );
                    }
                    for (i, v) in lv.iter().enumerate().skip(3) {
                        wg = wg.max(*v);
                        assert!(
                            *v <= 0.02,
                            "B={b} {name} {sig} {ear} band {i}: gains {v:+.3} dB"
                        );
                    }
                }
            }
        }
    }
    println!("worst below 8 kHz: level {wl:.3} dB, diff {wd:.1} dB; worst gain above: {wg:+.3} dB");
}

/// Level neutrality of `xfade` (D-016, D-203): its IN-BAND output power equals the shipped
/// `bin` synthesis's within 0.3 dB for every standard signal (decorrelated), B = 64 / 128 /
/// 256, both ears (measured worst -0.22 dB, pink B = 64 R: `bin`'s spurious energy at B = 64
/// also lands below 20 kHz; 4 kHz octave <= 0.10 dB). In-band = the input's band (octaves: fc/2..2fc, tones: ±1/3 octave,
/// white / pink: 20 Hz-20 kHz). `bin`'s TOTAL level is inflated by its block-edge spurious
/// energy (4 kHz octave: 13 % of its output power lies outside 2-8 kHz, `xfade` 2 %), so
/// the full-band tables of tests/levels.rs cannot compare the two.
#[test]
fn xfade_in_band_level_vs_bin() {
    use hrtf_core::levels::{make_inputs, period_for, render_steady, standard_shapes, Coherence};
    let n = period_for(FS);
    let mut worst = (0.0f64, String::new());
    for (sig, shape) in standard_shapes() {
        let (lo, hi) = match sig {
            "white" | "pink" => (20.0, 20_000.0),
            "tone 1 kHz" => (794.0, 1260.0),
            "tone 60 Hz" => (47.6, 75.6),
            _ => {
                let fc: f64 = sig
                    .trim_start_matches("oct ")
                    .trim_end_matches(" kHz")
                    .trim_end_matches(" Hz")
                    .parse::<f64>()
                    .unwrap()
                    * if sig.ends_with("kHz") { 1000.0 } else { 1.0 };
                (fc / 2.0, fc * 2.0)
            }
        };
        let inputs = make_inputs(Layout::Stereo, shape, Coherence::Decorrelated, n, FS);
        for b in [64usize, 128, 256] {
            let pw = |sy: UpmixSynth| {
                let mut c = RenderConfig::new(Layout::Stereo, true, b);
                c.upmix_params.synth = sy;
                let mut r = Renderer::new(kemar(), FS, c).unwrap();
                let (l, rr) = render_steady(&mut r, &inputs);
                [band_pow(&l, &[lo, hi])[1], band_pow(&rr, &[lo, hi])[1]]
            };
            let (x, bn) = (pw(UpmixSynth::Xfade), pw(UpmixSynth::Bin));
            let d = [10.0 * (x[0] / bn[0]).log10(), 10.0 * (x[1] / bn[1]).log10()];
            println!(
                "{sig:11} B={b}: in-band xfade - bin L {:+.3} R {:+.3} dB",
                d[0], d[1]
            );
            for v in d {
                if v.abs() > worst.0.abs() {
                    worst = (v, format!("{sig} B={b}"));
                }
                assert!(v.abs() <= 0.3, "{sig} B={b}: in-band {v:+.3} dB vs bin");
            }
        }
    }
    println!("worst {:+.3} dB at {}", worst.0, worst.1);
}

fn fnv(acc: u64, x: &[f32]) -> u64 {
    x.iter().fold(acc, |h, v| {
        v.to_bits()
            .to_le_bytes()
            .iter()
            .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3))
    })
}

/// Golden fingerprints of the default `xfade` synthesis (D-200..D-202, junction match on),
/// relocate and auto, B = 64 / 128 / 256, on 2 s of `music` plus a click. Generated by this
/// tree on the development host (same SIMD caveat as `upmix_v2::relocate_is_bit_identical_to_pre_v2`:
/// regenerate on another CPU, never loosen to a tolerance); change only with a decision record.
/// `GOLDEN_LEGACY` = the D-200 goldens, unchanged, now rendered with `pan_center = 1` (D-240:
/// the pre-D-240 pan law is bit-identical); `GOLDEN` = the default pan image law (D-240,
/// `pan_center = 0.5`, generated 2026-12-14).
#[test]
fn xfade_golden_fingerprints() {
    const GOLDEN_LEGACY: [(usize, u64, u64); 3] = [
        (64, 0x923b_eed3_33a9_bcea, 0xfd6a_aef1_bbab_647e),
        (128, 0x191d_88d7_0de6_10df, 0x7947_b94f_b0cd_83a4),
        (256, 0x0400_e2f8_e8a8_0d99, 0xb18c_a7f5_d72b_3834),
    ];
    const GOLDEN: [(usize, u64, u64); 3] = [
        (64, 0x307e_9f64_6dc2_28ba, 0xa932_3f87_5721_1a8a),
        (128, 0x0b27_8164_814e_a0a6, 0xe39c_fbf2_fbf4_bcb5),
        (256, 0x97cf_3d15_ba87_4fee, 0xd0f9_6289_c3cd_532b),
    ];
    assert_eq!(UpmixParams::default().pan_center, 0.5);
    let mut x = music(2.0);
    x[0][40_000] = 0.9;
    let mut bad = vec![];
    for (law, pc, table) in [
        ("legacy", Some(1.0), GOLDEN_LEGACY),
        ("default", None, GOLDEN),
    ] {
        for &(b, want_rel, want_auto) in &table {
            for (name, mode, want) in [
                ("relocate", UpmixMode::Relocate, want_rel),
                ("auto", UpmixMode::Auto, want_auto),
            ] {
                let mut c = RenderConfig::new(Layout::Stereo, true, b);
                c.upmix_params.mode = mode;
                if let Some(pc) = pc {
                    c.upmix_params.pan_center = pc;
                }
                let mut r = Renderer::new(kemar(), FS, c).unwrap();
                let n = x[0].len() / b * b;
                let (l, rr) = run(&mut r, &[x[0][..n].to_vec(), x[1][..n].to_vec()]);
                let got = fnv(fnv(0xcbf2_9ce4_8422_2325, &l), &rr);
                println!("{law} B={b} {name}: xfade fingerprint {got:#018x} (golden {want:#018x})");
                if got != want {
                    bad.push(format!("{law} B={b} {name}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "xfade goldens changed: {bad:?}");
}

/// Diagnostics (D-201): output energy above 22.1 kHz re the total (music, relocate: no kept
/// path, which passes the input's own > 22 kHz content; both ears) per synthesis. The KEMAR set
/// (44.1 kHz, resampled) has no content there: upmix off -60 / -76 dB.
#[test]
#[ignore]
fn ultrasonic_table() {
    let mx = music(4.0);
    for b in [64usize, 128, 256] {
        let mut line = format!("B={b}:");
        for (name, mode, sy, jm) in [
            ("bin", Some(UpmixMode::Relocate), UpmixSynth::Bin, false),
            (
                "xfade-nojm",
                Some(UpmixMode::Relocate),
                UpmixSynth::Xfade,
                false,
            ),
            ("xfade", Some(UpmixMode::Relocate), UpmixSynth::Xfade, true),
            ("bank", Some(UpmixMode::Relocate), UpmixSynth::Bank, false),
            ("off", None, UpmixSynth::Bin, false),
        ] {
            let (l, r) = render_j(mode, sy, jm, b, &mx);
            let s = FS as usize;
            let v: Vec<String> = [&l, &r]
                .iter()
                .map(|y| {
                    let p = band_pow(&y[s..], &[22_100.0]);
                    format!("{:.1}", 10.0 * (p[1] / (p[0] + p[1])).log10())
                })
                .collect();
            line += &format!(" {name} {}/{} dB;", v[0], v[1]);
        }
        println!("{line}");
    }
}
