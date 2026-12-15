//! Upmix v2 Stage 1.3 (D-180..), at B = 64/128/256: game stereo that already carries its own
//! reverb / early reflections (D-115).
//! * hard pans (az 45..90; cp_lin / lin / x3d laws) over a stereo-decorrelated reverb with
//!   early reflections (pre-delay 0..5 ms, DRR +12..-6 dB) and an uncorrelated bed
//!   (-40..-10 dB) are relocated: kept share of the pan's energy <= 0.1;
//! * lateral binaural bursts (az 60/90/120) with the same reverb stay kept (>= 0.9);
//! * music-like material (pads, panned instruments, reverb) with panned FX: keep-weight flips
//!   and the share of partial-weight cells (a partial split is a comb, D-072) stay small.
//!
//! Metric (as `upmix_v2_stage12.rs`): the keep weight of each band weighted by the TARGET
//! component's power in that band and block (the classifier's own 2B frames, bins >= 250 Hz).
//! Every assertion prints the numbers it checks; `probe_*` tests (ignored) print the full grids.
// The probes index per-block / per-ear arrays side by side.
#![allow(clippy::needless_range_loop)]
mod common;
use common::*;
use hrtf_core::conv::{BlockFft, Spectrum};
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};

const BLOCKS: [usize; 3] = [64, 128, 256];
const N: usize = 96000;
type St = [Vec<f32>; 2];

fn cfg(b: usize) -> RenderConfig {
    let mut c = RenderConfig::new(Layout::Stereo, true, b);
    c.upmix_params.mode = UpmixMode::Auto;
    c
}

/// Paul Kellet pink noise.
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

/// Event envelope: `att` samples linear attack, exponential decay `tau` samples, `len` long,
/// every `period` samples from 0.5 s + 37 (not block aligned).
fn events(n: usize, period: usize, att: f32, tau: f32, len: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            if i < 24037 {
                return 0.0;
            }
            let t = (i - 24037) % period;
            if t < len {
                (t as f32 / att).min(1.0) * (-(t as f32) / tau).exp()
            } else {
                0.0
            }
        })
        .collect()
}

/// Gunshot-like: 0.2 ms attack, tau 15 ms, 150 ms, every 450 ms.
fn shots_env(n: usize) -> Vec<f32> {
    events(n, 21600, 10.0, 720.0, 7200)
}

/// Footsteps: 1 ms attack, tau 25 ms, 100 ms, every 300 ms.
fn steps_env(n: usize) -> Vec<f32> {
    events(n, 14400, 48.0, 1200.0, 4800)
}

/// Speech-like syllabic AM (~4 Hz, irregular syllables with pauses), from 0.5 s.
fn speech_env(n: usize, seed: u64) -> Vec<f32> {
    let r = noise(64, seed, 1.0);
    (0..n)
        .map(|i| {
            if i < 24037 {
                return 0.0;
            }
            let t = (i - 24037) as f64 / FS;
            let syl = (t * 4.3) as usize;
            let ph = t * 4.3 - syl as f64;
            let a = r[syl % 64].abs() as f64;
            if a < 0.25 {
                0.0
            } else {
                (a * (std::f64::consts::PI * ph).sin().powf(1.5)) as f32
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Law {
    Cp,
    Lin,
    X3d,
}

/// Stereo gains (L, R) at azimuth az (deg, +left). cp_lin: constant power, angle linear;
/// lin: FAudio speakers at +-90; x3d: linear between speakers at +-45 (hard from 45).
fn gains(az: f64, law: Law) -> (f32, f32) {
    match law {
        Law::Cp => {
            let phi = std::f64::consts::FRAC_PI_4 * (1.0 - az / 90.0);
            (phi.cos() as f32, phi.sin() as f32)
        }
        Law::Lin => (
            ((1.0 + az / 90.0) / 2.0) as f32,
            ((1.0 - az / 90.0) / 2.0) as f32,
        ),
        Law::X3d => {
            let p = (az / 45.0).clamp(-1.0, 1.0);
            (((1.0 + p) / 2.0) as f32, ((1.0 - p) / 2.0) as f32)
        }
    }
}

fn pan(x: &[f32], az: f64, law: Law) -> St {
    let (gl, gr) = gains(az, law);
    [
        x.iter().map(|v| v * gl).collect(),
        x.iter().map(|v| v * gr).collect(),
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

/// Reverb kind. `Diffuse`: per channel an independent exponentially decaying noise tail
/// (T60 0.7 s, 1-pole low-passed ~8 kHz) from the pre-delay, its first 20 ms 6 dB hotter (a
/// dense, diffuse early-reflection cluster). `SamePos`: 8 discrete early reflections at the
/// SOURCE's pan position (identical in both channels, scaled by the pan gains; random signs,
/// -1 dB per ms over pre..pre+20 ms) plus the diffuse tail at -12 dB re the direct sound.
/// `Opposite`: 8 discrete reflections per channel at independent times (a coherent delayed
/// copy in the weak channel = a time-offset cue, D-082 class; informative only).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rk {
    Diffuse,
    SamePos,
    Opposite,
}

/// Unit-energy noise tail of one channel (`Rk::Diffuse`).
fn tail_ir(seed: u64, pre_ms: f64) -> Vec<f64> {
    let len = (0.7 * FS) as usize;
    let pre = (pre_ms * 1e-3 * FS).round() as usize;
    let r = noise(len, seed, 1.0);
    let mut h = vec![0.0f64; len];
    let mut lp = 0.0f64;
    for i in pre..len {
        lp += 0.65 * (r[i] as f64 - lp);
        let t = (i - pre) as f64 / FS;
        let boost = if t < 0.02 { 2.0 } else { 1.0 };
        h[i] = boost * lp * (-6.9 * t / 0.7).exp();
    }
    let e = h.iter().map(|v| v * v).sum::<f64>();
    h.iter().map(|v| v / e.sqrt()).collect()
}

/// Unit-energy discrete early reflections (8 taps from `pre_ms`, the first exactly there).
fn er_ir(seed: u64, pre_ms: f64) -> Vec<f64> {
    let pre = (pre_ms * 1e-3 * FS).round() as usize;
    let r = noise(16, seed, 1.0);
    let mut h = vec![0.0f64; pre + (0.021 * FS) as usize];
    for i in 0..8 {
        let t = if i == 0 {
            0.0
        } else {
            20.0 * r[i].abs() as f64
        };
        let s = if r[8 + i] >= 0.0 { 1.0 } else { -1.0 };
        h[pre + (t * 1e-3 * FS) as usize] += s * 10f64.powf(-t / 20.0);
    }
    let e = h.iter().map(|v| v * v).sum::<f64>();
    h.iter().map(|v| v / e.sqrt()).collect()
}

fn conv(x: &[f32], h: &[f64]) -> Vec<f32> {
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    hrtf_core::conv::convolve_f64(&xd, h)[..x.len()]
        .iter()
        .map(|v| *v as f32)
        .collect()
}

/// The stereo reverb of a dry mono source `x` whose direct sound has pan gains `g`, at
/// `drr` dB (direct energy `pd` / reverb energy).
fn reverb(x: &[f32], g: (f32, f32), pd: f64, rk: Rk, pre_ms: f64, drr: f64, seed: u64) -> St {
    let scale = |s: St, db: f64| -> St {
        let k = (pd / pw2(&s) * 10f64.powf(-db / 10.0)).sqrt() as f32;
        s.map(|c| c.iter().map(|v| v * k).collect())
    };
    match rk {
        Rk::Diffuse => scale(
            [
                conv(x, &tail_ir(seed, pre_ms)),
                conv(x, &tail_ir(seed + 1, pre_ms)),
            ],
            drr,
        ),
        Rk::Opposite => {
            let e = [er_ir(seed, pre_ms), er_ir(seed + 1, pre_ms)];
            let t = [tail_ir(seed + 2, pre_ms), tail_ir(seed + 3, pre_ms)];
            let f = |c: usize| -> Vec<f32> {
                let a = conv(x, &e[c]);
                let b = conv(x, &t[c]);
                a.iter().zip(&b).map(|(p, q)| p + q).collect()
            };
            scale([f(0), f(1)], drr)
        }
        Rk::SamePos => {
            let er = conv(x, &er_ir(seed, pre_ms));
            let ers = scale(
                [
                    er.iter().map(|v| v * g.0).collect(),
                    er.iter().map(|v| v * g.1).collect(),
                ],
                drr,
            );
            let tl = scale(
                [
                    conv(x, &tail_ir(seed + 2, pre_ms)),
                    conv(x, &tail_ir(seed + 3, pre_ms)),
                ],
                12.0,
            );
            mix(&ers, &tl, 1.0)
        }
    }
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

/// Uncorrelated pink bed `db` dB below the ACTIVE power of `st` (envelope `env` > 0).
fn over_bed(st: &St, env: &[f32], db: f64, seed: u64) -> St {
    let bed = [pink(N, seed), pink(N, seed + 1)];
    let act = env.iter().filter(|v| **v > 0.0).count().max(1) as f64;
    let pact = pw2(st) * env.len() as f64 / act;
    mix(
        st,
        &bed,
        (pact / pw2(&bed) * 10f64.powf(db / 10.0)).sqrt() as f32,
    )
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

/// Share of (block, band) cells with 0.1 < w < 0.9, among cells holding >= -40 dB of the
/// loudest band's power of the mixture `p` (a partial split is a comb, D-072).
fn partial(w: &[Vec<f32>], p: &[Vec<f64>], from: usize) -> f64 {
    let pmax = p[from..].iter().flatten().fold(0.0f64, |m, v| m.max(*v));
    let (mut n, mut c) = (0usize, 0usize);
    for k in from..w.len().min(p.len()) {
        for (wv, pv) in w[k].iter().zip(&p[k]) {
            if *pv >= 1e-4 * pmax {
                n += 1;
                c += usize::from(*wv > 0.1 && *wv < 0.9);
            }
        }
    }
    c as f64 / n.max(1) as f64
}

struct M {
    kept: f64,
    flips: usize,
    partial: f64,
}

fn measure(b: usize, s: &St, target: &St) -> M {
    let from = 19200 / b; // 0.4 s: past the start-up
    let w = weights(b, s);
    M {
        kept: kept(&w, &band_power(b, target), from),
        flips: flips(&w, from),
        partial: partial(&w, &band_power(b, s), from),
    }
}

/// Dry source of a scenario kind.
fn dry(kind: &str, seed: u64) -> (Vec<f32>, Vec<f32>) {
    let env = match kind {
        "shot" => shots_env(N),
        "step" => steps_env(N),
        _ => speech_env(N, seed + 100),
    };
    (mul(&pink(N, seed), &env), env)
}

/// Pan (direct) + its reverb (DRR dB) + bed (dB re the direct's active power).
/// Returns (mixture, direct).
#[allow(clippy::too_many_arguments)]
fn pan_scene(
    kind: &str,
    az: f64,
    law: Law,
    rk: Rk,
    pre: f64,
    drr: f64,
    bed: f64,
    seed: u64,
) -> (St, St) {
    let (x, env) = dry(kind, seed);
    let d = pan(&x, az, law);
    let rv = reverb(&x, gains(az, law), pw2(&d), rk, pre, drr, seed + 7);
    (over_bed(&mix(&d, &rv, 1.0), &env, bed, seed + 20), d)
}

/// Binaural (direct) + the same kind of reverb + bed (`SamePos` = at the source's lateral
/// position as a cp pan would place it: only for the pan scenes).
fn bin_scene(kind: &str, az: f64, rk: Rk, pre: f64, drr: f64, bed: f64, seed: u64) -> (St, St) {
    let (x, env) = dry(kind, seed);
    let d = binaural(&x, az);
    let rv = reverb(&x, (0.707, 0.707), pw2(&d), rk, pre, drr, seed + 7);
    (over_bed(&mix(&d, &rv, 1.0), &env, bed, seed + 20), d)
}

fn rk_env() -> Rk {
    match std::env::var("PROBE_RK").as_deref() {
        Ok("same") => Rk::SamePos,
        Ok("opp") => Rk::Opposite,
        _ => Rk::Diffuse,
    }
}

/// Harmonic tone (harmonics 1..`h` at 1/h^`tilt`) times a slow raised-cosine AM.
fn tone(n: usize, f0: f64, h: usize, tilt: f64, am_hz: f64, ph: f64) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let t = i as f64 / FS;
            let a = 0.6 + 0.4 * (2.0 * std::f64::consts::PI * am_hz * t + ph).cos();
            let v: f64 = (1..=h)
                .map(|k| {
                    let f = f0 * k as f64;
                    if f < 0.45 * FS {
                        (2.0 * std::f64::consts::PI * f * t + 0.7 * k as f64).sin()
                            / (k as f64).powf(tilt)
                    } else {
                        0.0
                    }
                })
                .sum();
            (0.05 * a * v) as f32
        })
        .collect()
}

fn add(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

/// Music-like bed: two harmonic chord instruments (cp -40 / +35) and a pink pad (centre),
/// each with its own diffuse reverb (pre-delay 10 ms, DRR 3 dB). All amplitude-panned.
fn music(seed: u64) -> St {
    let a = [110.0, 138.6, 164.8]
        .iter()
        .map(|f| tone(N, *f, 10, 1.0, 0.3, *f))
        .fold(vec![0.0; N], |x, y| add(&x, &y));
    let b = [220.0, 277.2, 329.6]
        .iter()
        .map(|f| tone(N, *f, 12, 1.5, 0.5, *f))
        .fold(vec![0.0; N], |x, y| add(&x, &y));
    let c: Vec<f32> = pink(N, seed)
        .iter()
        .enumerate()
        .map(|(i, v)| v * (0.7 + 0.3 * (i as f32 * 2.0e-4).sin()))
        .collect();
    let mut out: St = [vec![0.0; N], vec![0.0; N]];
    for (k, (x, az)) in [(a, -40.0), (b, 35.0), (c, 0.0)].into_iter().enumerate() {
        let d = pan(&x, az, Law::Cp);
        let rv = reverb(
            &x,
            gains(az, Law::Cp),
            pw2(&d),
            Rk::Diffuse,
            10.0,
            3.0,
            seed + 30 + 2 * k as u64,
        );
        out = mix(&mix(&out, &d, 1.0), &rv, 1.0);
    }
    out
}

/// Music + FX (`fx` at `db` dB re the music, over the FX's active time). Returns (mixture,
/// music, FX direct).
fn music_fx(fx: &str, db: f64) -> (St, St, St) {
    let m = music(51);
    let (x, env) = dry("shot", 52);
    let (d, rv) = match fx {
        "pan90" => {
            let d = pan(&x, 90.0, Law::X3d);
            let rv = reverb(
                &x,
                gains(90.0, Law::X3d),
                pw2(&d),
                Rk::Diffuse,
                1.0,
                6.0,
                53,
            );
            (d, rv)
        }
        "pan60same" => {
            let d = pan(&x, 60.0, Law::Cp);
            let rv = reverb(&x, gains(60.0, Law::Cp), pw2(&d), Rk::SamePos, 1.0, 6.0, 53);
            (d, rv)
        }
        _ => {
            let d = binaural(&x, 120.0);
            let rv = reverb(&x, (0.7, 0.7), pw2(&d), Rk::Diffuse, 1.0, 6.0, 53);
            (d, rv)
        }
    };
    let f = mix(&d, &rv, 1.0);
    let act = env.iter().filter(|v| **v > 0.0).count() as f64 / N as f64;
    let g = (pw2(&m) / pw2(&f) * act * 10f64.powf(db / 10.0)).sqrt() as f32;
    let dg = d.map(|c| c.iter().map(|v| v * g).collect());
    (mix(&m, &f, g), m, dg)
}

#[test]
#[ignore]
fn probe_music() {
    for b in probe_blocks() {
        for fx in ["pan90", "pan60same", "bin120"] {
            for db in [0.0, -10.0] {
                let (s, m, d) = music_fx(fx, db);
                let r = measure(b, &s, &d);
                let from = 19200 / b;
                let w = weights(b, &s);
                let km = kept(&w, &band_power(b, &m), from);
                println!(
                    "B={b} music + {fx} {db:+}: FX kept {:.3}, music kept {km:.3}, flips {}, partial {:.3}",
                    r.kept, r.flips, r.partial
                );
            }
        }
        let m = music(51);
        let r = measure(b, &m, &m);
        println!(
            "B={b} music alone: kept {:.3}, flips {}, partial {:.3}",
            r.kept, r.flips, r.partial
        );
    }
}

/// Music 2: music() plus a wide chorus pad (L = x, R = x delayed 1.5 +- 1 ms, 0.3 Hz: a
/// coherent time-offset source, kept) and a hi-hat (HF noise ticks, cp +30, 8 per s).
fn music2(seed: u64) -> St {
    let m = music(seed);
    let x = [196.0, 246.9, 293.7]
        .iter()
        .map(|f| tone(N, *f, 8, 1.2, 0.2, *f))
        .fold(vec![0.0; N], |x, y| add(&x, &y));
    let r: Vec<f32> = (0..N)
        .map(|i| {
            let d =
                (1.5e-3 + 1.0e-3 * (2.0 * std::f64::consts::PI * 0.3 * i as f64 / FS).sin()) * FS;
            let t = i as f64 - d;
            if t < 0.0 {
                0.0
            } else {
                let (k, f) = (t.floor() as usize, t - t.floor());
                ((1.0 - f) * x[k] as f64 + f * x[(k + 1).min(N - 1)] as f64) as f32
            }
        })
        .collect();
    let hh: Vec<f32> = noise(N, seed + 5, 0.3)
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = i % 6000;
            let mut y = *v * (-(t as f32) / 150.0).exp();
            if t > 1500 {
                y = 0.0;
            }
            y
        })
        .collect();
    let hp: Vec<f32> = hh
        .iter()
        .zip(std::iter::once(&0.0).chain(hh.iter()))
        .map(|(a, b)| a - b)
        .collect();
    let pad = [x, r];
    mix(&mix(&m, &pad, 0.7), &pan(&hp, 30.0, Law::Cp), 1.0)
}

/// Keep share, flips and partial-w cells for the scenes the Stage 1.2 review counted.
#[test]
#[ignore]
fn probe_flips() {
    for b in probe_blocks() {
        let mut out = Vec::new();
        let (s, d) = pan_scene("shot", 90.0, Law::X3d, Rk::Diffuse, 1.0, 6.0, -25.0, 3);
        out.push(("shot x3d90 diffuse pre1 drr6 bed-25", measure(b, &s, &d)));
        let (s, d) = pan_scene("shot", 90.0, Law::X3d, Rk::Diffuse, 0.0, 0.0, -30.0, 3);
        out.push(("shot x3d90 diffuse pre0 drr0 bed-30", measure(b, &s, &d)));
        let (s, d) = pan_scene("step", 90.0, Law::Cp, Rk::SamePos, 1.0, 6.0, -30.0, 3);
        out.push(("step cp90 samepos pre1 drr6 bed-30", measure(b, &s, &d)));
        let (s, d) = pan_scene("speech", 90.0, Law::X3d, Rk::Diffuse, 2.0, 6.0, -40.0, 3);
        out.push(("speech x3d90 diffuse pre2 drr6", measure(b, &s, &d)));
        let (s, d) = bin_scene("shot", 120.0, Rk::Diffuse, 1.0, 6.0, -30.0, 5);
        out.push(("bin shot 120 diffuse pre1 drr6 bed-30", measure(b, &s, &d)));
        let m2 = music2(61);
        out.push(("music2 alone (target = all)", measure(b, &m2, &m2)));
        let (x, _) = dry("shot", 62);
        let fx = pan(&x, 90.0, Law::X3d);
        let rv = reverb(
            &x,
            gains(90.0, Law::X3d),
            pw2(&fx),
            Rk::Diffuse,
            1.0,
            6.0,
            63,
        );
        let f = mix(&fx, &rv, 1.0);
        let g = (pw2(&m2) / pw2(&f) * 0.25).sqrt() as f32;
        let s = mix(&m2, &f, g);
        let fxg = fx.map(|c| c.iter().map(|v| v * g).collect());
        out.push(("music2 + shot x3d90 rev (FX target)", measure(b, &s, &fxg)));
        for (n, m) in out {
            println!(
                "B={b} {n:40}: kept {:.3} flips {:3} partial {:.3}",
                m.kept, m.flips, m.partial
            );
        }
    }
}

/// Probe filters from the environment (PROBE_B=128, PROBE_KIND=shot,step).
fn probe_blocks() -> Vec<usize> {
    std::env::var("PROBE_B")
        .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or(BLOCKS.to_vec())
}
fn probe_az(d: &[f64]) -> Vec<f64> {
    std::env::var("PROBE_AZ")
        .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or(d.to_vec())
}
fn probe_kinds() -> Vec<String> {
    std::env::var("PROBE_KIND")
        .unwrap_or("shot,step,speech".into())
        .split(',')
        .map(String::from)
        .collect()
}

#[test]
#[ignore]
fn probe_pan_reverb() {
    for b in probe_blocks() {
        for kind in probe_kinds() {
            let kind = kind.as_str();
            for law in [Law::Cp, Law::Lin, Law::X3d] {
                if let Ok(l) = std::env::var("PROBE_LAW") {
                    if !format!("{law:?}").eq_ignore_ascii_case(&l) {
                        continue;
                    }
                }
                for az in probe_az(&[45.0, 60.0, 75.0, 90.0]) {
                    let mut line = format!("B={b} {kind:6} {law:?} az{az}:");
                    for pre in [0.0, 1.0, 2.0, 5.0] {
                        for drr in [12.0, 6.0, 0.0, -6.0] {
                            for bed in [-40.0, -25.0, -10.0] {
                                let (s, d) = pan_scene(kind, az, law, rk_env(), pre, drr, bed, 3);
                                let m = measure(b, &s, &d);
                                line += &format!(" {:.2}", m.kept);
                            }
                            line += "|";
                        }
                        line += "  ";
                    }
                    println!("{line}");
                }
            }
        }
    }
}

#[test]
#[ignore]
fn probe_binaural_reverb() {
    for b in probe_blocks() {
        for kind in probe_kinds() {
            let kind = kind.as_str();
            for az in probe_az(&[60.0, 90.0, 120.0, -90.0]) {
                let mut line = format!("B={b} {kind:6} bin az{az}:");
                for pre in [0.0, 2.0, 5.0] {
                    for drr in [12.0, 6.0, 0.0, -6.0] {
                        for bed in [-40.0, -25.0] {
                            let (s, d) = bin_scene(kind, az, rk_env(), pre, drr, bed, 5);
                            let m = measure(b, &s, &d);
                            line += &format!(" {:.2}", m.kept);
                        }
                        line += "|";
                    }
                    line += "  ";
                }
                println!("{line}");
            }
        }
    }
}

/// PROBE_SCEN = "pan:shot:x3d:90:pre:drr:bed" | "bin:shot:90:pre:drr:bed"; per-block dump.
#[test]
#[ignore]
fn probe_trace() {
    let sc = std::env::var("PROBE_SCEN").unwrap_or("pan:shot:x3d:90:1:6:-25".into());
    let f: Vec<&str> = sc.split(':').collect();
    let num = |i: usize| f[i].parse::<f64>().unwrap();
    let (s, d) = if f[0] == "pan" {
        let law = match f[2] {
            "cp" => Law::Cp,
            "lin" => Law::Lin,
            _ => Law::X3d,
        };
        pan_scene(f[1], num(3), law, rk_env(), num(4), num(5), num(6), 3)
    } else {
        bin_scene(f[1], num(2), rk_env(), num(3), num(4), num(5), 5)
    };
    for b in probe_blocks() {
        let p = band_power(b, &d);
        let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
        let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
        let (k0, k1) = (22000 / b, 70000 / b);
        for k in 0..k1 {
            let (a, e) = (k * b, (k + 1) * b);
            r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
            if k < k0 {
                continue;
            }
            let u = r.upmixer().unwrap();
            let dg = u.classifier_diag();
            let nb = dg.len() - 1;
            let pt: f64 = p[k].iter().sum();
            let w: Vec<String> = u
                .estimates()
                .iter()
                .map(|e| format!("{:.2}", e.w_keep))
                .collect();
            let c0: Vec<String> = dg[..nb].iter().map(|x| format!("{:.2}", x[6])).collect();
            let c1: Vec<String> = dg[..nb].iter().map(|x| format!("{:.2}", x[1])).collect();
            let x = dg[nb];
            println!(
                "B={b} k{k:4} P{:6.1} bb: lf {:6.1} fl {:2} ild {:6.1} fr {:.2} e {:.2} q {:.2} rs {:5.1} rw {:5.1} x {:5.2} lw {:5.1} | w {} | e {} | cs {}",
                10.0 * pt.max(1e-30).log10(),
                x[0], x[2] as u8, x[4], x[5], x[6], x[7], x[8], x[9], x[10], x[11],
                w.join(" "), c0.join(" "), c1.join(" ")
            );
        }
    }
}

/// Frame-mute run (D-180 (a)) on binaural onsets (same cases as `probe_bin_confirm`): per
/// run length N = 2..4 the largest min(frame-mute dominance of onset blocks 2..N) where block 1
/// had >= 18 dB; the run is confirmed only if that min is >= 14 dB over the run span. Blocks
/// whose frame dominance is < 6 dB (no onset of one channel: the run stops) count as -inf.
#[test]
#[ignore]
fn probe_bin_run() {
    let n = 24000;
    for b in probe_blocks() {
        let mut worst = [(f32::MIN, 0.0f64, 0.0f64); 3];
        for seed in [77u64, 78, 79] {
            let src = match seed {
                77 => pink(n, seed),
                78 => noise(n, seed, 0.3),
                _ => {
                    let w = pink(n, seed);
                    let mut y = 0.0f32;
                    w.iter()
                        .map(|v| {
                            y += 0.1 * (v - y);
                            3.0 * y
                        })
                        .collect()
                }
            };
            for el in [-30.0, 0.0, 30.0, 60.0] {
                for i in 0..72 {
                    let az = -180.0 + 5.0 * i as f64;
                    let m = kemar().set.nearest(az, el);
                    for off in [0usize, b / 3, b - 7] {
                        for rev in [false, true] {
                            let t0 = 4 * b * 8 + off;
                            let env: Vec<f32> = (0..n)
                                .map(|t| {
                                    if t < t0 {
                                        0.0
                                    } else {
                                        let u = (t - t0) as f32;
                                        (u / 10.0).min(1.0) * (-u / 720.0).exp()
                                    }
                                })
                                .collect();
                            let x = mul(&src, &env);
                            let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
                            let mut s: St = [0, 1].map(|e| {
                                hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0))[..n]
                                    .iter()
                                    .map(|v| *v as f32)
                                    .collect()
                            });
                            if rev {
                                let pd = pw2(&s);
                                let rv =
                                    reverb(&x, (0.7, 0.7), pd, Rk::Diffuse, 0.0, 0.0, seed + 9);
                                s = mix(&s, &rv, 1.0);
                            }
                            let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
                            let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
                            let (mut doms, mut first) = (Vec::new(), None);
                            for k in 0..n / b {
                                let (a, e) = (k * b, (k + 1) * b);
                                r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
                                let d = r.upmixer().unwrap().classifier_diag();
                                let x = d[d.len() - 1];
                                if first.is_none() && x[5] > 0.0 {
                                    first = Some(k);
                                }
                                // The run needs the louder channel's onset (frame dominance >= 6 dB)
                                // in every block; elsewhere it cannot start or continue.
                                if first.is_some() && doms.len() < 4 {
                                    doms.push(if x[4] <= -6.0 { x[3] } else { f32::MIN });
                                }
                            }
                            if doms.len() == 4 && doms[0] >= 18.0 {
                                for nn in 2..=4 {
                                    let v = doms[1..nn].iter().fold(f32::MAX, |a, b| a.min(*b));
                                    if v > worst[nn - 2].0 {
                                        worst[nn - 2] = (v, az, el);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        println!(
            "B={b}: worst run minimum N=2 {:?} N=3 {:?} N=4 {:?}",
            worst[0], worst[1], worst[2]
        );
    }
}

/// KEMAR far/near power ratio (dB) over log-spaced 300-2000 Hz and 300-16000 Hz (pink
/// weighting = equal weight per log frequency), the most negative over all directions.
#[test]
#[ignore]
fn probe_kemar_ild() {
    let set = &kemar().set;
    let ratio = |m: usize, f0: f64, f1: f64| -> f64 {
        let mut p = [0.0f64; 2];
        for e in 0..2 {
            let h = composite(m, e, 1.0);
            for i in 0..48 {
                let f = f0 * (f1 / f0).powf(i as f64 / 47.0);
                let w = 2.0 * std::f64::consts::PI * f / FS;
                let (mut re, mut im) = (0.0, 0.0);
                for (n, v) in h.iter().enumerate() {
                    re += v * (w * n as f64).cos();
                    im -= v * (w * n as f64).sin();
                }
                p[e] += re * re + im * im;
            }
        }
        10.0 * (p[0].min(p[1]) / p[0].max(p[1])).log10()
    };
    let (mut lf, mut bb) = ((0.0f64, 0usize), (0.0f64, 0usize));
    for m in 0..set.len() {
        let (a, b) = (ratio(m, 300.0, 2000.0), ratio(m, 300.0, 16000.0));
        if a < lf.0 {
            lf = (a, m);
        }
        if b < bb.0 {
            bb = (b, m);
        }
    }
    let m90 = set.nearest(90.0, 0.0);
    println!(
        "KEMAR weak/strong: 300-2k worst {:.1} dB (m {}), 300-16k worst {:.1} dB (m {}); az90: {:.1} / {:.1}",
        lf.0, lf.1, bb.0, bb.1, ratio(m90, 300.0, 2000.0), ratio(m90, 300.0, 16000.0)
    );
}

/// Binaural shot onsets, every KEMAR direction (5 deg) at elevations -30..+60, three
/// sub-block offsets, three source seeds (pink, white, low-passed), dry or with a diffuse
/// reverb (pre 0, DRR 0): the largest raw-mute window dominance (D-180) in blocks whose frame
/// dominance is >= 6 dB (elsewhere no band can act on it), which must stay below KEEP_MUTE_DB
/// (18). (Median-plane sources, L ~ R, read as huge window dominance after the in-phase
/// removal but never pass the frame dominance precondition.)
#[test]
#[ignore]
fn probe_bin_confirm() {
    let n = 24000;
    for b in probe_blocks() {
        let mut worst = (f32::MIN, 0.0f64, 0.0f64, 0usize, 0u64, false);
        let mut cases = 0usize;
        for seed in [77u64, 78, 79] {
            let src = match seed {
                77 => pink(n, seed),
                78 => noise(n, seed, 0.3),
                _ => {
                    let w = pink(n, seed);
                    let mut y = 0.0f32;
                    w.iter()
                        .map(|v| {
                            y += 0.1 * (v - y);
                            3.0 * y
                        })
                        .collect()
                }
            };
            for el in [-30.0, 0.0, 30.0, 60.0] {
                for i in 0..72 {
                    let az = -180.0 + 5.0 * i as f64;
                    let m = kemar().set.nearest(az, el);
                    for off in [0usize, b / 3, b - 7] {
                        for rev in [false, true] {
                            let t0 = 4 * b * 8 + off;
                            let env: Vec<f32> = (0..n)
                                .map(|t| {
                                    if t < t0 {
                                        0.0
                                    } else {
                                        let u = (t - t0) as f32;
                                        (u / 10.0).min(1.0) * (-u / 720.0).exp()
                                    }
                                })
                                .collect();
                            let x = mul(&src, &env);
                            let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
                            let mut s: St = [0, 1].map(|e| {
                                hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0))[..n]
                                    .iter()
                                    .map(|v| *v as f32)
                                    .collect()
                            });
                            if rev {
                                let pd = pw2(&s);
                                let rv =
                                    reverb(&x, (0.7, 0.7), pd, Rk::Diffuse, 0.0, 0.0, seed + 9);
                                s = mix(&s, &rv, 1.0);
                            }
                            cases += 1;
                            let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
                            let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
                            for k in 0..n / b {
                                let (a, e) = (k * b, (k + 1) * b);
                                r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
                                let d = r.upmixer().unwrap().classifier_diag();
                                let x = d[d.len() - 1][0];
                                // Only where the classifier could act: frame dominance >= 6 dB.
                                if x != 0.0 && x > worst.0 && d[d.len() - 1][4] <= -6.0 {
                                    worst = (x, az, el, off, seed, rev);
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("B={b}: {cases} cases; largest window dominance {worst:?}");
    }
}

/// KEMAR worst (all directions) far/near ratio per frequency, 1/3 octave smoothed.
#[test]
#[ignore]
fn probe_kemar_ild_freq() {
    let set = &kemar().set;
    let mut line = String::new();
    for fc in [
        300.0, 500.0, 700.0, 1000.0, 1250.0, 1500.0, 1750.0, 2000.0, 2500.0,
    ] {
        let mut worst = (0.0f64, 0usize);
        for m in 0..set.len() {
            let mut p = [0.0f64; 2];
            for e in 0..2 {
                let h = composite(m, e, 1.0);
                for i in 0..9 {
                    let f = fc * 2f64.powf((i as f64 - 4.0) / 24.0);
                    let w = 2.0 * std::f64::consts::PI * f / FS;
                    let (mut re, mut im) = (0.0, 0.0);
                    for (n, v) in h.iter().enumerate() {
                        re += v * (w * n as f64).cos();
                        im -= v * (w * n as f64).sin();
                    }
                    p[e] += re * re + im * im;
                }
            }
            let r = 10.0 * (p[0].min(p[1]) / p[0].max(p[1])).log10();
            if r < worst.0 {
                worst = (r, m);
            }
        }
        line += &format!(" {fc}: {:.1} (m{})", worst.0, worst.1);
    }
    println!("KEMAR worst 1/3-oct ILD:{line}");
}

#[test]
#[ignore]
fn probe_w() {
    let sc = std::env::var("PROBE_SCEN").unwrap();
    let f: Vec<&str> = sc.split(':').collect();
    let num = |i: usize| f[i].parse::<f64>().unwrap();
    let (s, d) = if f[0] == "pan" {
        let law = match f[2] {
            "cp" => Law::Cp,
            "lin" => Law::Lin,
            _ => Law::X3d,
        };
        pan_scene(f[1], num(3), law, rk_env(), num(4), num(5), num(6), 3)
    } else {
        bin_scene(f[1], num(2), rk_env(), num(3), num(4), num(5), 5)
    };
    for b in probe_blocks() {
        let p = band_power(b, &d);
        let w = weights(b, &s);
        for k in 0..w.len() {
            let pt: f64 = p[k].iter().sum();
            if pt > 1e-3 * 1e3 {
                let ws: Vec<String> = w[k].iter().map(|v| format!("{v:.2}")).collect();
                println!("B={b} k{k:4} P{:6.1} w {}", 10.0 * pt.log10(), ws.join(" "));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Gated tests (Stage 1.3). Known limits (D-185, DESIGN-upmix-v2 §7) are printed, not gated.
// ---------------------------------------------------------------------------------------

/// Known limits (D-185, DESIGN-upmix-v2 §7 13-15): a bed only 10 dB down hides the pan's
/// silent channel while an early reverb / tail is new content in it (B >= 128; B = 64 only
/// with a wet reverb and no pre-delay); at B = 256 a very wet reverb (DRR -6 dB) or one
/// starting within the 10.7 ms frame at DRR 0 is in every frame the frame-mute run sees, and
/// the window alone confirms after the onset block. Returns why a cell is not gated.
fn pan_limit(b: usize, rk: Rk, pre: f64, drr: f64, bed: f64) -> Option<&'static str> {
    if b == 128 && rk == Rk::SamePos && pre < 0.5 && drr.abs() < 3.0 && bed < -15.0 {
        // D-187: a later ER band onset with the tail rising in the quiet channel leaves the
        // verdict (fail toward kept): 0.17 (pre-change 0.40-0.46).
        return Some("D-187 band leaves the verdict");
    }
    if bed > -15.0 && (b >= 128 || (drr < -3.0 && pre < 1.5)) {
        return Some("bed -10 + reverb");
    }
    if drr < -3.0 && pre < 0.5 {
        return Some("wet, no pre-delay (window gate 20 / 22 dB, D-186)");
    }
    if b >= 256 && drr < -3.0 {
        return Some("B=256, wet");
    }
    if b >= 256 && drr < 9.0 && pre < 2.5 {
        return Some("B=256, early reverb (window gate 22 dB, D-186)");
    }
    if b >= 256 && drr < 3.0 && pre > 4.0 {
        return Some("B=256, reverb inside the frame");
    }
    None
}

/// Hard pans over game reverbs, B = `b`: x3d az 90 (= lin 90 / cp 90 / x3d >= 45: the other
/// channel silent) and lin az 75 (other channel -20.8 dB); gunshots over a diffuse decorrelated
/// reverb (pre-delay 0-5 ms, DRR +12..-6 dB), footsteps with same-position ERs + diffuse tail;
/// beds -40..-10 dB. Kept share of the pan's (direct) energy <= 0.1 outside the known limits.
fn hard_pan_over_reverb(b: usize) {
    let (mut worst, mut lim, mut fails) = (0.0f64, Vec::new(), Vec::new());
    for (kind, rk) in [("shot", Rk::Diffuse), ("step", Rk::SamePos)] {
        for (law, az) in [(Law::X3d, 90.0), (Law::Lin, 75.0)] {
            let mut line = format!("B={b} {kind} {law:?} az{az} {rk:?}:");
            let mut cell = 0usize;
            for pre in [0.0, 1.0, 2.0, 5.0] {
                for drr in [12.0, 6.0, 0.0, -6.0] {
                    for bed in [-40.0, -25.0, -10.0] {
                        let (s, d) = pan_scene(kind, az, law, rk, pre, drr, bed, 3);
                        let k = measure(b, &s, &d).kept;
                        line += &format!(" {k:.2}");
                        if let Some(why) = pan_limit(b, rk, pre, drr, bed) {
                            lim.push(format!(
                                "{law:?}{az} pre{pre} drr{drr} bed{bed} ({why}): {k:.2}"
                            ));
                            // A known limit must not be worse than before Stage 1.3.
                            let src = 2 * usize::from(kind == "step") + usize::from(az < 80.0);
                            let pre13 = PRE13_PAN[b.trailing_zeros() as usize - 6][src][cell];
                            if k > pre13 + 0.02 {
                                fails.push(format!(
                                    "LIMIT {kind} {law:?}{az} pre{pre} drr{drr} bed{bed}: {k:.3} > pre-change {pre13}"
                                ));
                            }
                            cell += 1;
                            continue;
                        }
                        cell += 1;
                        worst = worst.max(k);
                        if k > 0.1 {
                            fails.push(format!(
                                "{kind} {law:?}{az} {rk:?} pre{pre} drr{drr} bed{bed}: {k:.3}"
                            ));
                        }
                    }
                    line += "|";
                }
            }
            println!("{line}");
        }
    }
    println!(
        "B={b}: gated worst {worst:.3}; known limits (not gated): {}",
        lim.join("; ")
    );
    assert!(fails.is_empty(), "B={b}: kept > 0.1: {}", fails.join("; "));
}

/// Pre-change (Stage 1.2) kept shares of the `hard_pan_over_reverb` grid (pre x DRR x bed),
/// from evidence/stage13/probe_grid_pre13.txt (shot, diffuse) and probe_samepos_pre13.txt (step,
/// same-position): [B 64/128/256][shot x3d90, shot lin75, step x3d90, step lin75][48].
const PRE13_PAN: [[[f64; 48]; 4]; 3] = [
    [
        [
            0.76, 0.69, 0.05, 0.76, 0.69, 0.11, 0.73, 0.67, 0.36, 0.65, 0.60, 0.20, 0.87, 0.62,
            0.02, 0.87, 0.62, 0.02, 0.86, 0.64, 0.06, 0.75, 0.68, 0.13, 0.66, 0.00, 0.00, 0.66,
            0.00, 0.00, 0.65, 0.13, 0.00, 0.54, 0.32, 0.00, 0.66, 0.00, 0.00, 0.66, 0.00, 0.00,
            0.65, 0.11, 0.00, 0.53, 0.30, 0.00,
        ],
        [
            0.00, 0.00, 0.02, 0.02, 0.02, 0.05, 0.07, 0.11, 0.29, 0.29, 0.29, 0.13, 0.00, 0.00,
            0.02, 0.02, 0.02, 0.02, 0.11, 0.13, 0.06, 0.43, 0.43, 0.11, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
        ],
        [
            0.68, 0.36, 0.02, 0.61, 0.38, 0.02, 0.16, 0.11, 0.00, 0.16, 0.02, 0.00, 0.67, 0.07,
            0.00, 0.68, 0.07, 0.00, 0.64, 0.09, 0.00, 0.18, 0.02, 0.00, 0.70, 0.02, 0.00, 0.68,
            0.00, 0.00, 0.55, 0.00, 0.00, 0.02, 0.00, 0.00, 0.57, 0.02, 0.00, 0.55, 0.02, 0.00,
            0.52, 0.00, 0.00, 0.00, 0.00, 0.00,
        ],
        [
            0.00, 0.00, 0.02, 0.00, 0.03, 0.02, 0.04, 0.04, 0.00, 0.02, 0.02, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
        ],
    ],
    [
        [
            0.94, 0.90, 0.07, 0.93, 0.91, 0.56, 0.92, 0.90, 0.75, 0.92, 0.90, 0.29, 0.93, 0.88,
            0.05, 0.93, 0.88, 0.70, 0.92, 0.87, 0.74, 0.91, 0.89, 0.17, 0.93, 0.61, 0.00, 0.93,
            0.86, 0.07, 0.92, 0.85, 0.19, 0.91, 0.87, 0.09, 0.69, 0.00, 0.00, 0.68, 0.00, 0.00,
            0.67, 0.00, 0.00, 0.67, 0.16, 0.00,
        ],
        [
            0.00, 0.00, 0.04, 0.04, 0.04, 0.18, 0.36, 0.42, 0.59, 0.69, 0.69, 0.27, 0.00, 0.00,
            0.05, 0.05, 0.05, 0.16, 0.69, 0.69, 0.71, 0.82, 0.82, 0.17, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.02, 0.20, 0.16, 0.14, 0.73, 0.76, 0.09, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
        ],
        [
            0.84, 0.66, 0.16, 0.82, 0.55, 0.10, 0.46, 0.40, 0.00, 0.23, 0.21, 0.00, 0.84, 0.38,
            0.15, 0.84, 0.31, 0.15, 0.68, 0.27, 0.13, 0.30, 0.25, 0.02, 0.84, 0.29, 0.00, 0.84,
            0.27, 0.00, 0.60, 0.19, 0.00, 0.38, 0.02, 0.00, 0.74, 0.00, 0.15, 0.73, 0.00, 0.14,
            0.47, 0.00, 0.03, 0.00, 0.00, 0.00,
        ],
        [
            0.00, 0.03, 0.14, 0.00, 0.13, 0.09, 0.04, 0.06, 0.00, 0.02, 0.00, 0.00, 0.00, 0.03,
            0.13, 0.00, 0.00, 0.13, 0.00, 0.00, 0.10, 0.04, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.00, 0.15, 0.00, 0.00, 0.13,
            0.00, 0.00, 0.03, 0.00, 0.00, 0.00,
        ],
    ],
    [
        [
            0.97, 0.96, 0.79, 0.97, 0.95, 0.85, 0.96, 0.96, 0.73, 0.95, 0.92, 0.54, 0.97, 0.95,
            0.61, 0.97, 0.95, 0.88, 0.96, 0.94, 0.72, 0.87, 0.84, 0.54, 0.97, 0.91, 0.61, 0.97,
            0.91, 0.77, 0.96, 0.92, 0.54, 0.85, 0.79, 0.47, 0.97, 0.83, 0.07, 0.97, 0.83, 0.53,
            0.96, 0.82, 0.48, 0.85, 0.71, 0.26,
        ],
        [
            0.00, 0.00, 0.34, 0.35, 0.32, 0.74, 0.83, 0.83, 0.68, 0.90, 0.90, 0.54, 0.00, 0.02,
            0.46, 0.66, 0.64, 0.85, 0.88, 0.92, 0.72, 0.86, 0.84, 0.54, 0.00, 0.00, 0.45, 0.57,
            0.58, 0.74, 0.81, 0.81, 0.54, 0.84, 0.79, 0.45, 0.00, 0.00, 0.00, 0.24, 0.24, 0.40,
            0.49, 0.52, 0.48, 0.71, 0.70, 0.26,
        ],
        [
            0.81, 0.76, 0.20, 0.75, 0.67, 0.13, 0.71, 0.69, 0.00, 0.62, 0.61, 0.00, 0.84, 0.76,
            0.19, 0.77, 0.69, 0.05, 0.68, 0.62, 0.02, 0.74, 0.73, 0.00, 0.84, 0.75, 0.03, 0.77,
            0.66, 0.03, 0.68, 0.57, 0.02, 0.58, 0.54, 0.00, 0.81, 0.38, 0.01, 0.74, 0.38, 0.01,
            0.62, 0.38, 0.00, 0.18, 0.18, 0.00,
        ],
        [
            0.02, 0.14, 0.22, 0.10, 0.20, 0.14, 0.36, 0.40, 0.00, 0.13, 0.02, 0.00, 0.00, 0.11,
            0.14, 0.00, 0.12, 0.12, 0.02, 0.06, 0.02, 0.02, 0.00, 0.00, 0.00, 0.12, 0.02, 0.00,
            0.12, 0.02, 0.02, 0.05, 0.02, 0.03, 0.00, 0.00, 0.00, 0.00, 0.01, 0.00, 0.00, 0.01,
            0.00, 0.00, 0.00, 0.00, 0.00, 0.00,
        ],
    ],
];

#[test]
fn hard_pan_over_reverb_b64() {
    hard_pan_over_reverb(64);
}
#[test]
fn hard_pan_over_reverb_b128() {
    hard_pan_over_reverb(128);
}
#[test]
fn hard_pan_over_reverb_b256() {
    hard_pan_over_reverb(256);
}

/// Pre-change (Stage 1.2) minimum kept share of `binaural_with_reverb_kept` over az / pre-delay
/// / bed per (B, kind, DRR) (evidence/stage13/probe_grid_pre13.txt), minus the tolerance
/// (0.02; B = 64: 0.09, DESIGN §7 limit 16), capped at 0.9.
fn pre_bin_min(b: usize, kind: &str, drr: f64) -> f64 {
    let i = [12.0, 6.0, 0.0, -6.0]
        .iter()
        .position(|d| *d == drr)
        .unwrap();
    let t: [f64; 4] = match (b, kind) {
        (64, "shot") => [0.99, 0.98, 0.89, 0.74],
        (64, _) => [0.98, 0.94, 0.59, 0.18],
        (128, "shot") => [1.0, 0.98, 0.93, 0.92],
        (128, _) => [0.99, 0.98, 0.56, 0.29],
        (_, "shot") => [1.0, 1.0, 0.99, 0.95],
        _ => [1.0, 0.83, 0.56, 0.30],
    };
    let tol = if b == 64 { 0.09 } else { 0.02 };
    (t[i] - tol).min(0.9)
}

/// Lateral binaural shots / footsteps (az 60 / 90 / 120 / -90) with the same diffuse reverb
/// (pre-delay 0 / 2 / 5 ms, DRR +12..-6 dB) over beds -40 / -25 dB: every cell at least the
/// pre-change minimum of its (B, kind, DRR) group minus 0.02 (B = 64: 0.09, limit 16), capped
/// at 0.9 (`pre_bin_min`); below 0.9 the weak-direct-sound limit applies (DESIGN §7 4/5).
#[test]
fn binaural_with_reverb_kept() {
    let mut fails = Vec::new();
    for &b in &BLOCKS {
        let mut worst = 1.0f64;
        for kind in ["shot", "step"] {
            for az in [60.0, 90.0, 120.0, -90.0] {
                let mut line = format!("B={b} {kind} bin az{az}:");
                for pre in [0.0, 2.0, 5.0] {
                    for drr in [12.0, 6.0, 0.0, -6.0] {
                        for bed in [-40.0, -25.0] {
                            let (s, d) = bin_scene(kind, az, Rk::Diffuse, pre, drr, bed, 5);
                            let k = measure(b, &s, &d).kept;
                            line += &format!(" {k:.2}");
                            let min = pre_bin_min(b, kind, drr);
                            worst = worst.min(k);
                            if k < min {
                                fails.push(format!("B={b} {kind} az{az} pre{pre} drr{drr} bed{bed}: {k:.3} (< {min})"));
                            }
                        }
                        line += "|";
                    }
                }
                println!("{line}");
            }
        }
        println!("B={b}: worst {worst:.3}");
    }
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// Music-like material (panned chord instruments, centre pad, their reverbs) with panned or
/// binaural FX: partial-weight cells (a comb, D-072) <= 3 %, flips printed; the hard-panned
/// FX (+ reverb) relocated (<= 0.1), the music relocated.
#[test]
fn music_with_fx_partial_and_flips() {
    for &b in &BLOCKS {
        for fx in ["pan90", "pan60same", "bin120"] {
            for db in [0.0, -10.0] {
                let (s, m, d) = music_fx(fx, db);
                let r = measure(b, &s, &d);
                let from = 19200 / b;
                let km = kept(&weights(b, &s), &band_power(b, &m), from);
                println!(
                    "B={b} music + {fx} {db:+}: FX kept {:.3}, music kept {km:.3}, flips {} / 2 s, partial {:.3}",
                    r.kept, r.flips, r.partial
                );
                assert!(r.partial <= 0.03, "partial {:.3}", r.partial);
                assert!(km <= 0.05, "music kept {km:.3}");
                if fx.starts_with("pan") {
                    assert!(r.kept <= 0.1, "panned FX kept {:.3}", r.kept);
                    // B = 256: 22 dB window gate (D-186), pre-change level (0.035 kept, 4 flips).
                    let fmax = if b >= 256 { 4 } else { 0 };
                    assert!(r.flips <= fmax, "panned FX flips {}", r.flips);
                } else {
                    // Binaural FX under music at 0 dB is a mixture (mostly relocated by the
                    // mixture veto before Stage 1.3 too): not less kept than pre-change
                    // (0.010 / 0.097 / 0.099 at B = 64/128/256; 0 at -10 dB), flips <= 4.
                    let pre = if db < -5.0 {
                        0.0
                    } else {
                        [0.010, 0.097, 0.099][b.trailing_zeros() as usize - 6]
                    };
                    assert!(
                        r.kept >= pre - 0.02,
                        "binaural FX kept {:.3} (pre-change {pre})",
                        r.kept
                    );
                    assert!(r.flips <= 4, "binaural FX flips {}", r.flips);
                }
            }
        }
    }
}

/// RBJ band-pass (0 dB peak) at `fc`, Q 4.32 (1/3 octave), applied twice.
fn bandpass(x: &[f32], fc: f64) -> Vec<f32> {
    let w0 = 2.0 * std::f64::consts::PI * fc / FS;
    let al = w0.sin() / (2.0 * 4.32);
    let a0 = 1.0 + al;
    let (b0, b2, a1, a2) = (al / a0, -al / a0, -2.0 * w0.cos() / a0, (1.0 - al) / a0);
    let mut y: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    for _ in 0..2 {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in y.iter_mut() {
            let x0 = *v;
            let o = b0 * x0 + b2 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x0, y1, o);
            *v = o;
        }
    }
    y.iter().map(|v| *v as f32).collect()
}

/// Raw-mute confirmations (flags 2 / 4 of the broadband diagnostics) on binaural narrowband
/// bursts (1/3 octave at `fc`), every KEMAR direction el -30..60, 3 sub-block offsets.
fn narrowband_mutes(b: usize, fc: f64, step: usize) -> (usize, usize, Vec<String>) {
    let n = 24000;
    let src = bandpass(&noise(n, 91, 1.0), fc);
    let (mut cases, mut hits, mut list) = (0, 0, Vec::new());
    for el in [-30.0, 0.0, 30.0, 60.0] {
        for i in (0..72).step_by(step) {
            let az = -180.0 + 5.0 * i as f64;
            let m = kemar().set.nearest(az, el);
            for off in [0usize, b / 3, b - 7] {
                let t0 = 4 * b * 8 + off;
                let env: Vec<f32> = (0..n)
                    .map(|t| {
                        if t < t0 {
                            0.0
                        } else {
                            let u = (t - t0) as f32;
                            (u / 10.0).min(1.0) * (-u / 2400.0).exp()
                        }
                    })
                    .collect();
                let xd: Vec<f64> = mul(&src, &env).iter().map(|v| *v as f64).collect();
                let s: St = [0, 1].map(|e| {
                    hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0))[..n]
                        .iter()
                        .map(|v| *v as f32)
                        .collect()
                });
                let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
                let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
                let mut hit = false;
                for k in 0..n / b {
                    let (a, e) = (k * b, (k + 1) * b);
                    r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
                    let d = r.upmixer().unwrap().classifier_diag();
                    hit |= (d[d.len() - 1][2] as u8) & 6 != 0;
                }
                cases += 1;
                if hit {
                    hits += 1;
                    list.push(format!("az{az} el{el} off{off}"));
                }
            }
        }
    }
    (cases, hits, list)
}

/// Opus review r14 item 3: binaural 1/3-octave bursts at 1-2 kHz (where a far ear can be
/// 17-21 dB down) over all KEMAR directions must never confirm a raw mute.
#[test]
#[ignore]
fn probe_narrowband_mute() {
    for b in probe_blocks() {
        for fc in [1000.0, 1250.0, 1600.0, 2000.0] {
            let (c, h, l) = narrowband_mutes(b, fc, 1);
            println!(
                "B={b} fc {fc}: {h} / {c} cases muted {:?}",
                &l[..l.len().min(8)]
            );
        }
    }
}

/// Opus review r14 item 2: a centred (L = R) bass burst together with a lateral binaural HF
/// burst. The bass is all "in-phase", so after the in-phase removal it would read as an
/// infinitely dominant low band while the binaural HF part gives the frame its dominance:
/// the raw-mute verdict also needs >= 6 dB RAW low-band dominance. The binaural part stays
/// kept (>= 0.9) and no raw mute is confirmed.
#[test]
fn centred_bass_with_lateral_binaural_hf_kept() {
    for &b in &BLOCKS {
        for az in [90.0, -90.0, 120.0] {
            let env = shots_env(N);
            let w = pink(N, 71);
            let mut y = 0.0f32;
            let bass: Vec<f32> = w
                .iter()
                .map(|v| {
                    y += 0.08 * (v - y);
                    4.0 * y
                })
                .collect();
            let hp: Vec<f32> = noise(N, 72, 0.5)
                .windows(2)
                .map(|p| p[1] - p[0])
                .chain(std::iter::once(0.0))
                .collect();
            let bass = mul(&bass, &env);
            let d = binaural(&mul(&hp, &env), az);
            let s = mix(&d, &[bass.clone(), bass], 1.0);
            let m = measure(b, &s, &d);
            let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
            let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
            let mut mutes = 0;
            for k in 0..N / b {
                let (a, e) = (k * b, (k + 1) * b);
                r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
                let g = r.upmixer().unwrap().classifier_diag();
                mutes += usize::from((g[g.len() - 1][2] as u8) & 6 != 0);
            }
            println!(
                "B={b} centred bass + binaural HF az {az}: HF kept {:.3}, mute blocks {mutes}",
                m.kept
            );
            assert!(
                m.kept >= 0.9,
                "B={b} az {az}: binaural HF kept {:.3}",
                m.kept
            );
            assert_eq!(mutes, 0, "B={b} az {az}: raw mute confirmed");
        }
    }
}

/// Opus review r14 item 3: binaural 1/3-octave bursts at 1-2 kHz (a far ear can be 17-21
/// dB down there) never confirm a raw mute (every 30 deg of azimuth, el -30..60, 3 offsets;
/// `probe_narrowband_mute` runs every KEMAR direction).
#[test]
fn narrowband_binaural_never_muted() {
    for &b in &BLOCKS {
        for fc in [1000.0, 1250.0, 1600.0, 2000.0] {
            let (c, h, l) = narrowband_mutes(b, fc, 6);
            println!("B={b} fc {fc}: {h} / {c} muted {l:?}");
            assert_eq!(h, 0, "B={b} fc {fc}: {l:?}");
        }
    }
}

/// Raw-mute margins on the worst KEMAR directions of `probe_bin_confirm` / `probe_bin_run`
/// (binaural shot onsets, pink / white / low-passed sources, dry and reverberant, 3
/// offsets): largest window dominance (frame dominance >= 6 dB) and largest frame-mute run
/// minimum over the confirming span, >= 2 dB (window, 20 dB gate) / 3 dB (run, 14 dB) under
/// their thresholds.
#[test]
fn kemar_worst_directions_margins() {
    let n = 24000;
    let dirs = [
        (25.0, -30.0),
        (-60.0, -30.0),
        (-115.0, -30.0),
        (-125.0, -30.0),
        (145.0, -30.0),
        (-145.0, -30.0),
        (120.0, 0.0),
        (150.0, 0.0),
        (-80.0, -30.0),
        (-110.0, -30.0),
    ];
    for &b in &BLOCKS {
        let need = ((5e-3 * FS / b as f64).ceil() as usize).max(2);
        let (mut wmax, mut rmax, mut nrun) = (f32::MIN, f32::MIN, 0usize);
        let mut wat = String::new();
        for seed in [77u64, 78, 79] {
            let src = match seed {
                77 => pink(n, seed),
                78 => noise(n, seed, 0.3),
                _ => {
                    let w = pink(n, seed);
                    let mut y = 0.0f32;
                    w.iter()
                        .map(|v| {
                            y += 0.1 * (v - y);
                            3.0 * y
                        })
                        .collect()
                }
            };
            for &(az, el) in &dirs {
                let m = kemar().set.nearest(az, el);
                for off in [0usize, b / 3, b - 7] {
                    for rev in [false, true] {
                        let t0 = 32 * b + off;
                        let env: Vec<f32> = (0..n)
                            .map(|t| {
                                if t < t0 {
                                    0.0
                                } else {
                                    let u = (t - t0) as f32;
                                    (u / 10.0).min(1.0) * (-u / 720.0).exp()
                                }
                            })
                            .collect();
                        let x = mul(&src, &env);
                        let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
                        let mut s: St = [0, 1].map(|e| {
                            hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0))[..n]
                                .iter()
                                .map(|v| *v as f32)
                                .collect()
                        });
                        if rev {
                            let pd = pw2(&s);
                            s = mix(
                                &s,
                                &reverb(&x, (0.7, 0.7), pd, Rk::Diffuse, 0.0, 0.0, seed + 9),
                                1.0,
                            );
                        }
                        let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
                        let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
                        let (mut doms, mut first) = (Vec::new(), None);
                        for k in 0..n / b {
                            let (a, e) = (k * b, (k + 1) * b);
                            r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
                            let d = r.upmixer().unwrap().classifier_diag();
                            let x = d[d.len() - 1];
                            if x[0] != 0.0 && x[4] <= -6.0 && x[0] > wmax {
                                wmax = x[0];
                                wat = format!("az {az} el {el} off {off} seed {seed} rev {rev} block {k} raw {:.1}", x[1]);
                            }
                            if first.is_none() && x[5] > 0.0 {
                                first = Some(k);
                            }
                            if first.is_some() && doms.len() < need {
                                doms.push(if x[4] <= -6.0 { x[3] } else { f32::MIN });
                            }
                        }
                        if doms.len() == need && doms[0] >= 18.0 {
                            nrun += 1;
                            rmax = rmax.max(doms[1..].iter().fold(f32::MAX, |a, v| a.min(*v)));
                        }
                    }
                }
            }
        }
        println!("B={b}: worst window dominance {wmax:.1} dB at {wat} (gate {}), worst run minimum {rmax:.1} dB (gate 14)", if b >= 256 { 22 } else { 20 });
        println!("B={b}: {nrun} frame-mute runs started");
        if b >= 256 {
            // At B = 256 an ITD-race sliver short enough to hide the far ear never holds the
            // 10 % low-band share the frame run needs: no binaural run starts, so the run
            // margin is moot there (the window margin below protects B = 256).
            assert_eq!(
                nrun, 0,
                "B={b}: binaural frame-mute runs started: gate the run margin"
            );
        } else {
            assert!(
                nrun >= 1,
                "B={b}: no frame-mute run started: the run margin is untested"
            );
            assert!(rmax <= 11.0, "B={b}: run margin {rmax:.1}");
        }
        let gate = if b >= 256 { 22.0 } else { 20.0 };
        assert!(
            wmax <= gate - 2.0,
            "B={b}: window margin {wmax:.1} (gate {gate})"
        );
        if b >= 256 {
            assert!(
                wmax <= gate - 3.0,
                "B={b}: window margin {wmax:.1} (gate {gate})"
            );
        }
    }
}

/// Opus re-review item 3: a hard-panned gunshot followed 5-15 ms later by a binaural HF-only
/// burst on the same side (az 90): the burst must not inherit the shot's mute verdict
/// (its own low-band test cannot pass: it has no low band); its energy stays kept >= 0.9.
#[test]
fn binaural_hf_after_hard_pan_not_inherited() {
    for &b in &BLOCKS {
        for gap_ms in [5.0, 10.0, 15.0] {
            let env = shots_env(N);
            let shot = pan(&mul(&pink(N, 81), &env), 90.0, Law::X3d);
            let gap = (gap_ms * 1e-3 * FS) as usize;
            let env2: Vec<f32> = (0..N)
                .map(|i| if i >= gap { env[i - gap] } else { 0.0 })
                .collect();
            let hp: Vec<f32> = noise(N, 82, 0.5)
                .windows(2)
                .map(|p| p[1] - p[0])
                .chain(std::iter::once(0.0))
                .collect();
            let hp2: Vec<f32> = hp
                .windows(2)
                .map(|p| p[1] - p[0])
                .chain(std::iter::once(0.0))
                .collect();
            let d = binaural(&mul(&hp2, &env2), 90.0);
            let s = mix(&shot, &d, 1.0);
            let m = measure(b, &s, &d);
            println!(
                "B={b} shot + binaural HF {gap_ms} ms later: HF kept {:.3}",
                m.kept
            );
            // Within two blocks of the shot (B = 256: 5 ms) the burst is part of the shot's own
            // onset blocks for the classifier; at B = 64, 5 ms it lands inside the shot's
            // frame-mute hold (up to 3 blocks, D-185 item 9): >= 0.7 there (0.72 / 0.76; 0.03 at
            // B = 64 before D-187).
            let min = if (b == 64 && gap_ms < 7.0) || (b == 256 && gap_ms < 7.0) {
                0.7
            } else {
                0.9
            };
            assert!(
                m.kept >= min,
                "B={b} gap {gap_ms} ms: binaural HF kept {:.3}",
                m.kept
            );
        }
    }
}

#[test]
#[ignore]
fn probe_hf_after_pan() {
    let b: usize = std::env::var("PROBE_B")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(128);
    let env = shots_env(N);
    let shot = pan(&mul(&pink(N, 81), &env), 90.0, Law::X3d);
    let gap = (5e-3 * FS) as usize;
    let env2: Vec<f32> = (0..N)
        .map(|i| if i >= gap { env[i - gap] } else { 0.0 })
        .collect();
    let hp: Vec<f32> = noise(N, 82, 0.5)
        .windows(2)
        .map(|p| p[1] - p[0])
        .chain(std::iter::once(0.0))
        .collect();
    let hp2: Vec<f32> = hp
        .windows(2)
        .map(|p| p[1] - p[0])
        .chain(std::iter::once(0.0))
        .collect();
    let d = binaural(&mul(&hp2, &env2), 90.0);
    let s = mix(&shot, &d, 1.0);
    let p = band_power(b, &d);
    let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    for k in 0..(26000 / b) {
        let (a, e) = (k * b, (k + 1) * b);
        r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
        if k * b < 23500 {
            continue;
        }
        let u = r.upmixer().unwrap();
        let g = u.classifier_diag();
        let w: Vec<String> = u
            .estimates()
            .iter()
            .map(|e| format!("{:.2}", e.w_keep))
            .collect();
        let pd: Vec<String> = p[k]
            .iter()
            .map(|v| format!("{:5.1}", 10.0 * v.max(1e-30).log10()))
            .collect();
        let rw: Vec<String> = g[..g.len() - 1]
            .iter()
            .map(|x| format!("{:5.1}", x[9]))
            .collect();
        let fr: Vec<String> = g[..g.len() - 1]
            .iter()
            .map(|x| format!("{:.1}", x[5]))
            .collect();
        println!(
            "k{k} fl {} bbfr {:.2} | w {} | HFpow {} | rw {} | fr {}",
            g[g.len() - 1][2],
            g[g.len() - 1][5],
            w.join(" "),
            pd.join(" "),
            rw.join(" "),
            fr.join(" ")
        );
    }
}
