//! Upmix v2: speech / dialogue in game stereo (D-195..), at B = 64/128/256.
//! Synthetic voiced speech (glottal harmonic source with a declining, accented f0, four
//! moving formants, syllabic envelope with smooth 30-50 ms attacks, words and pauses, with
//! fricative / plosive noise onsets) as game dialogue usually arrives:
//! * (a) centred mono and (b) amplitude-panned (cp / lin / x3d laws) voices are relocated;
//! * (c) panned voices with their own stereo reverb (diffuse decorrelated tail or same-position
//!   ERs + tail; pre-delay, DRR) and / or an uncorrelated ambience bed are relocated;
//! * (d) KEMAR-binaural voices (3D-positioned by the game) at many directions, dry or with
//!   reverb, stay kept (D-028: fail toward kept).
//!
//! Metric as `upmix_v2_stage13.rs`: each band's keep weight weighted by the DIRECT voice's
//! power in that band and block (the classifier's own 2B frames, bins >= 250 Hz), from 0.6 s.
//! `probe_*` tests (ignored) print full grids; the gated tests print what they assert.
#![allow(clippy::needless_range_loop)]
mod common;
use common::*;
use hrtf_core::conv::{BlockFft, Spectrum};
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixMode};
use std::f64::consts::PI;

const BLOCKS: [usize; 3] = [64, 128, 256];
const N: usize = 144000;
type St = [Vec<f32>; 2];

/// Auto mode with the slow raw mute ON (D-195 is opt-in; the default is off, D-198).
fn cfg(b: usize) -> RenderConfig {
    let mut c = RenderConfig::new(Layout::Stereo, true, b);
    c.upmix_params.mode = UpmixMode::Auto;
    c.upmix_params.keep_slow_mute = true;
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

/// Two-pole resonator (formant) with unit gain at its centre (approx.).
#[derive(Clone, Copy, Default)]
struct Res {
    y: [f64; 2],
}

impl Res {
    fn tick(&mut self, x: f64, f: f64, bw: f64) -> f64 {
        let r = (-PI * bw / FS).exp();
        let a1 = 2.0 * r * (2.0 * PI * f / FS).cos();
        let a2 = -r * r;
        let g = 1.0 - r; // ~unit peak gain
        let y = g * x + a1 * self.y[0] + a2 * self.y[1];
        self.y = [y, self.y[0]];
        y
    }
}

/// Synthetic speech, mono, from 0.5 s: returns (voice, activity envelope).
/// `f0` the speaker's base pitch (Hz, ~110 male / ~210 female).
fn voice(n: usize, seed: u64, f0: f64) -> (Vec<f32>, Vec<f32>) {
    // Vowel formants F1..F4 (Hz; Peterson-Barney-like) and bandwidths.
    const V: [[f64; 4]; 5] = [
        [730.0, 1090.0, 2440.0, 3400.0],
        [270.0, 2290.0, 3010.0, 3500.0],
        [300.0, 870.0, 2240.0, 3300.0],
        [530.0, 1840.0, 2480.0, 3500.0],
        [570.0, 840.0, 2410.0, 3300.0],
    ];
    const BW: [f64; 4] = [80.0, 100.0, 140.0, 200.0];
    let r = noise(4096, seed, 1.0);
    let u = |i: usize| (r[i % 4096] as f64 + 1.0) / 2.0; // 0..1
                                                         // Syllable schedule: (start, voiced length, vowel, accent, fricative onset length, plosive).
    let mut syl = Vec::new();
    let mut t = 0.5 * FS;
    let mut k = 0usize;
    while t < n as f64 {
        let nsyl = 2 + (u(k) * 4.0) as usize; // word of 2-5 syllables
        k += 1;
        for _ in 0..nsyl {
            let len = (0.12 + 0.14 * u(k)) * FS;
            let vow = (u(k + 1) * 5.0) as usize % 5;
            let acc = if u(k + 2) > 0.6 { 1.12 } else { 1.0 };
            let fric = if u(k + 3) > 0.6 {
                (0.05 + 0.06 * u(k + 4)) * FS
            } else {
                0.0
            };
            let plos = fric == 0.0 && u(k + 5) > 0.6;
            k += 6;
            syl.push((t + fric, len, vow, acc, fric, plos));
            t += fric + len + (0.02 + 0.05 * u(k)) * FS;
            k += 1;
        }
        t += (0.12 + 0.25 * u(k)) * FS; // pause between words / phrases
        k += 1;
    }
    let fr = noise(n, seed + 1, 1.0);
    let (mut vo, mut un, mut env) = (vec![0.0f64; n], vec![0.0f64; n], vec![0.0f32; n]);
    let mut res = [Res::default(); 4];
    let mut fres_n = [Res::default(); 2];
    let (mut fres, mut ph) = (V[0], 0.0f64);
    let mut f0s = f0;
    let mut si = 0usize;
    for i in 0..n {
        let ti = i as f64;
        while si + 1 < syl.len() && ti >= syl[si + 1].0 - syl[si + 1].4 {
            si += 1;
        }
        let (st, len, vow, acc, fric, plos) = syl[si];
        // Voiced amplitude: 40 ms raised-cosine attack, 60 ms release (smooth syllable onsets).
        let (att, rel) = (0.04 * FS, 0.06 * FS);
        let x = ti - st;
        let av = if x < 0.0 || x > len {
            0.0
        } else {
            let a = if x < att {
                0.5 - 0.5 * (PI * x / att).cos()
            } else {
                1.0
            };
            let b = if x > len - rel {
                0.5 - 0.5 * (PI * (len - x) / rel).cos()
            } else {
                1.0
            };
            a * b
        };
        // Unvoiced: fricative noise before the vowel (10 ms attack, 15 ms release), plosive
        // 6 ms burst 8 ms before the vowel.
        let xf = ti - (st - fric);
        let an = if fric > 0.0 && (0.0..fric).contains(&xf) {
            let a = (xf / (0.01 * FS)).min(1.0);
            let b = ((fric - xf) / (0.015 * FS)).min(1.0);
            a * b
        } else if plos && (0.0..0.006 * FS).contains(&(x + 0.008 * FS)) {
            1.5
        } else {
            0.0
        };
        // f0: phrase declination (-20 % over 2.5 s), syllable accent, 5.3 Hz drift.
        let decl = 1.0 - 0.2 * ((ti / FS - 0.5) / 2.5).clamp(0.0, 1.0);
        let tgt = f0 * decl * acc * (1.0 + 0.02 * (2.0 * PI * 5.3 * ti / FS).sin());
        f0s += 0.003 * (tgt - f0s);
        ph += f0s / FS;
        ph -= ph.floor();
        // Glottal source: harmonics to 7 kHz, -6 dB/oct after radiation, plus aspiration.
        let mut g = 0.0f64;
        let mut h = 1usize;
        while h as f64 * f0s < 7000.0 {
            g += (2.0 * PI * h as f64 * ph).sin() / h as f64;
            h += 1;
        }
        g += 0.03 * fr[i] as f64;
        // Formant targets glide (~15 ms); parallel formant resonators, lower ones stronger.
        for j in 0..4 {
            fres[j] += 0.0015 * (V[vow][j] - fres[j]);
        }
        for j in 0..4 {
            vo[i] += res[j].tick(g * av, fres[j], BW[j]) * [1.0, 0.6, 0.3, 0.2][j];
        }
        // Fricative / burst noise: two resonators per syllable (/sh/ 2.8 kHz, /f/-like 4.5,
        // /s/ 6.2 kHz; bandwidths 1.5-3 kHz), as real fricatives peak at 2.5-8 kHz.
        let (fc, bw) = [(2800.0, 1500.0), (4500.0, 3000.0), (6200.0, 2500.0)][si % 3];
        let z = fres_n[0].tick(fr[i] as f64 * an, fc, bw);
        un[i] = fres_n[1].tick(z, fc, bw);
        env[i] = if av > 0.0 || an > 0.0 { 1.0 } else { 0.0 };
    }
    // Unvoiced segments 10 dB below the voiced ones (RMS over their active samples).
    let rms = |v: &[f64]| {
        let (s, c) = v
            .iter()
            .filter(|x| x.abs() > 0.0)
            .fold((0.0, 0usize), |a, x| (a.0 + x * x, a.1 + 1));
        (s / c.max(1) as f64).sqrt()
    };
    let k = 0.316 * rms(&vo) / rms(&un).max(1e-30);
    let g = 0.1 / rms(&vo).max(1e-30);
    let out = vo
        .iter()
        .zip(&un)
        .map(|(v, u)| (g * (v + k * u)) as f32)
        .collect();
    (out, env)
}

#[derive(Clone, Copy, Debug)]
enum Law {
    Cp,
    Lin,
    X3d,
}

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

/// KEMAR binaural (DF-equalised, as a game's HRTF renderer delivers it).
fn binaural(x: &[f32], az: f64, el: f64) -> St {
    let m = kemar().set.nearest(az, el);
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let f = |e: usize| -> Vec<f32> {
        let y = hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0));
        y[..x.len()].iter().map(|v| *v as f32).collect()
    };
    [f(0), f(1)]
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rk {
    /// Per channel an independent decaying noise tail (T60 `t60`, ~8 kHz LP), first 20 ms +6 dB.
    Diffuse,
    /// 8 ERs at the source's pan position (both channels, pan gains) + diffuse tail -12 dB.
    SamePos,
}

fn tail_ir(seed: u64, pre_ms: f64, t60: f64) -> Vec<f64> {
    let len = (t60 * FS) as usize;
    let pre = (pre_ms * 1e-3 * FS).round() as usize;
    let r = noise(len + pre, seed, 1.0);
    let mut h = vec![0.0f64; len + pre];
    let mut lp = 0.0f64;
    for i in pre..len + pre {
        lp += 0.65 * (r[i] as f64 - lp);
        let t = (i - pre) as f64 / FS;
        let boost = if t < 0.02 { 2.0 } else { 1.0 };
        h[i] = boost * lp * (-6.9 * t / t60).exp();
    }
    let e = h.iter().map(|v| v * v).sum::<f64>();
    h.iter().map(|v| v / e.sqrt()).collect()
}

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

fn mix(a: &St, b: &St, g: f32) -> St {
    let f = |i: usize| a[i].iter().zip(&b[i]).map(|(x, y)| x + g * y).collect();
    [f(0), f(1)]
}

fn pw2(s: &St) -> f64 {
    s.iter().flatten().map(|v| (*v as f64).powi(2)).sum::<f64>()
}

/// Stereo reverb of the dry voice whose direct sound has pan gains `g`, at `drr` dB re `pd`.
#[allow(clippy::too_many_arguments)]
fn reverb(
    x: &[f32],
    g: (f32, f32),
    pd: f64,
    rk: Rk,
    pre: f64,
    drr: f64,
    t60: f64,
    seed: u64,
) -> St {
    let scale = |s: St, db: f64| -> St {
        let k = (pd / pw2(&s) * 10f64.powf(-db / 10.0)).sqrt() as f32;
        s.map(|c| c.iter().map(|v| v * k).collect())
    };
    match rk {
        Rk::Diffuse => scale(
            [
                conv(x, &tail_ir(seed, pre, t60)),
                conv(x, &tail_ir(seed + 1, pre, t60)),
            ],
            drr,
        ),
        Rk::SamePos => {
            let er = conv(x, &er_ir(seed, pre));
            let ers = scale(
                [
                    er.iter().map(|v| v * g.0).collect(),
                    er.iter().map(|v| v * g.1).collect(),
                ],
                drr,
            );
            let tl = scale(
                [
                    conv(x, &tail_ir(seed + 2, pre, t60)),
                    conv(x, &tail_ir(seed + 3, pre, t60)),
                ],
                12.0,
            );
            mix(&ers, &tl, 1.0)
        }
    }
}

/// Uncorrelated pink bed `db` dB below the ACTIVE power of `st`.
fn over_bed(st: &St, env: &[f32], db: f64, seed: u64) -> St {
    if db < -90.0 {
        return st.clone();
    }
    let bed = [pink(N, seed), pink(N, seed + 1)];
    let act = env.iter().filter(|v| **v > 0.0).count().max(1) as f64;
    let pact = pw2(st) * env.len() as f64 / act;
    mix(
        st,
        &bed,
        (pact / pw2(&bed) * 10f64.powf(db / 10.0)).sqrt() as f32,
    )
}

/// Scene description: direct voice placement + reverb + bed.
#[derive(Clone, Copy, Debug)]
enum Place {
    Pan(Law, f64),
    Bin(f64, f64),
}

#[derive(Clone, Copy, Debug)]
struct Scene {
    place: Place,
    /// None = dry.
    rk: Option<Rk>,
    pre: f64,
    drr: f64,
    t60: f64,
    /// Uncorrelated bed (dB re the direct's active power; <= -99 = none).
    bed: f64,
    f0: f64,
    seed: u64,
}

impl Scene {
    fn pan(law: Law, az: f64) -> Self {
        Scene {
            place: Place::Pan(law, az),
            rk: None,
            pre: 0.0,
            drr: 0.0,
            t60: 0.7,
            bed: -99.0,
            f0: 120.0,
            seed: 3,
        }
    }
    fn bin(az: f64, el: f64) -> Self {
        Scene {
            place: Place::Bin(az, el),
            ..Scene::pan(Law::Cp, 0.0)
        }
    }
    fn rev(self, rk: Rk, pre: f64, drr: f64) -> Self {
        Scene {
            rk: Some(rk),
            pre,
            drr,
            ..self
        }
    }
    fn bed(self, bed: f64) -> Self {
        Scene { bed, ..self }
    }
    fn voice(self, f0: f64, seed: u64) -> Self {
        Scene { f0, seed, ..self }
    }
    /// (mixture, direct).
    fn build(&self) -> (St, St) {
        let (x, env) = voice(N, self.seed, self.f0);
        let (d, g) = match self.place {
            Place::Pan(law, az) => (pan(&x, az, law), gains(az, law)),
            Place::Bin(az, el) => (binaural(&x, az, el), (0.707, 0.707)),
        };
        let s = match self.rk {
            Some(rk) => {
                let rv = reverb(
                    &x,
                    g,
                    pw2(&d),
                    rk,
                    self.pre,
                    self.drr,
                    self.t60,
                    self.seed + 7,
                );
                mix(&d, &rv, 1.0)
            }
            None => d.clone(),
        };
        (over_bed(&s, &env, self.bed, self.seed + 20), d)
    }
}

/// Per block: every band's keep weight.
fn weights(b: usize, s: &St) -> Vec<Vec<f32>> {
    weights_slow(b, s, true)
}

/// As `weights`, with the default upmix parameters.
fn weights_default(b: usize, s: &St) -> Vec<Vec<f32>> {
    let mut c = RenderConfig::new(Layout::Stereo, true, b);
    c.upmix_params.mode = UpmixMode::Auto;
    weights_cfg(c, s)
}

/// As `weights`, with the slow raw mute (D-195) on or off.
fn weights_slow(b: usize, s: &St, slow: bool) -> Vec<Vec<f32>> {
    let mut c = cfg(b);
    c.upmix_params.keep_slow_mute = slow;
    weights_cfg(c, s)
}

fn weights_cfg(c: RenderConfig, s: &St) -> Vec<Vec<f32>> {
    let b = c.block;
    let mut r = Renderer::new(kemar(), FS, c).unwrap();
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

/// (kept share of the direct voice, flips).
fn measure(b: usize, sc: &Scene) -> (f64, usize) {
    let (s, d) = sc.build();
    let from = 28800 / b; // 0.6 s
    let w = weights(b, &s);
    (kept(&w, &band_power(b, &d), from), flips(&w, from))
}

/// Measure many scenes in parallel (results in order).
fn measure_all(b: usize, sc: &[Scene]) -> Vec<(f64, usize)> {
    let nt = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(12);
    let out = std::sync::Mutex::new(vec![(0.0, 0usize); sc.len()]);
    let next = std::sync::atomic::AtomicUsize::new(0);
    kemar();
    std::thread::scope(|s| {
        for _ in 0..nt {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= sc.len() {
                    break;
                }
                let r = measure(b, &sc[i]);
                out.lock().unwrap()[i] = r;
            });
        }
    });
    out.into_inner().unwrap()
}

fn probe_blocks() -> Vec<usize> {
    std::env::var("PROBE_B")
        .map(|s| s.split(',').map(|v| v.parse().unwrap()).collect())
        .unwrap_or(BLOCKS.to_vec())
}

// ---------------------------------------------------------------------------------------
// Scene sets.
// ---------------------------------------------------------------------------------------

/// (a) + (b): centred and amplitude-panned dry voices, two speakers.
fn set_pans() -> Vec<(String, Scene)> {
    let mut v = Vec::new();
    for (f0, seed) in [(120.0, 3), (210.0, 11)] {
        for (law, az) in [
            (Law::Cp, 0.0),
            (Law::Cp, 15.0),
            (Law::Cp, 30.0),
            (Law::Cp, -45.0),
            (Law::Cp, 60.0),
            (Law::Cp, 75.0),
            (Law::Cp, 90.0),
            (Law::Lin, 75.0),
            (Law::X3d, 30.0),
            (Law::X3d, -90.0),
        ] {
            v.push((
                format!("f0 {f0} {law:?} {az}"),
                Scene::pan(law, az).voice(f0, seed),
            ));
        }
    }
    v
}

/// (c): panned voices with their own stereo reverb and / or an ambience bed.
fn set_pan_rev() -> Vec<(String, Scene)> {
    let mut v = Vec::new();
    for (law, az) in [
        (Law::Cp, 0.0),
        (Law::Cp, 30.0),
        (Law::Cp, 60.0),
        (Law::Lin, 75.0),
        (Law::X3d, 90.0),
    ] {
        for rk in [Rk::Diffuse, Rk::SamePos] {
            for pre in [0.0, 5.0, 20.0] {
                for drr in [12.0, 6.0, 0.0, -6.0] {
                    v.push((
                        format!("{law:?} {az} {rk:?} pre{pre} drr{drr}"),
                        Scene::pan(law, az).rev(rk, pre, drr),
                    ));
                }
            }
        }
        for bed in [-25.0, -15.0, -10.0] {
            v.push((
                format!("{law:?} {az} bed{bed}"),
                Scene::pan(law, az).bed(bed),
            ));
            v.push((
                format!("{law:?} {az} Diffuse pre5 drr6 bed{bed}"),
                Scene::pan(law, az).rev(Rk::Diffuse, 5.0, 6.0).bed(bed),
            ));
        }
    }
    // A second (higher, f0 210 Hz) speaker in the hard-pan cells.
    for (law, az) in [(Law::Lin, 75.0), (Law::X3d, 90.0)] {
        for (rk, pre, drr) in [
            (Rk::Diffuse, 5.0, 12.0),
            (Rk::Diffuse, 5.0, 6.0),
            (Rk::SamePos, 5.0, 6.0),
            (Rk::SamePos, 0.0, 12.0),
        ] {
            v.push((
                format!("f0 210 {law:?} {az} {rk:?} pre{pre} drr{drr}"),
                Scene::pan(law, az).rev(rk, pre, drr).voice(210.0, 11),
            ));
        }
    }
    v
}

/// (d): KEMAR-binaural voices (median plane excluded: L == R, D-036).
fn set_bin(full: bool) -> Vec<(String, Scene)> {
    let mut v = Vec::new();
    let azs: Vec<f64> = if full {
        (1..24)
            .filter(|i| *i != 12)
            .map(|i| i as f64 * 15.0)
            .collect()
    } else {
        vec![30.0, 60.0, 90.0, 120.0, 150.0, -45.0, -90.0, -135.0]
    };
    for &az in &azs {
        for el in [0.0, -30.0, 30.0] {
            if !full && el != 0.0 {
                continue;
            }
            v.push((format!("bin {az} el{el} dry"), Scene::bin(az, el)));
        }
        for drr in [12.0, 6.0, 0.0] {
            v.push((
                format!("bin {az} el0 Diffuse pre5 drr{drr}"),
                Scene::bin(az, 0.0).rev(Rk::Diffuse, 5.0, drr),
            ));
        }
        v.push((
            format!("bin {az} el0 Diffuse pre0 drr6"),
            Scene::bin(az, 0.0).rev(Rk::Diffuse, 0.0, 6.0),
        ));
        v.push((
            format!("bin {az} el0 bed-20"),
            Scene::bin(az, 0.0).bed(-20.0),
        ));
        v.push((
            format!("bin {az} el0 f0 210"),
            Scene::bin(az, 0.0).voice(210.0, 11),
        ));
    }
    v
}

fn print_set(name: &str, set: &[(String, Scene)]) {
    for b in probe_blocks() {
        let sc: Vec<Scene> = set.iter().map(|x| x.1).collect();
        let r = measure_all(b, &sc);
        let mean = r.iter().map(|x| x.0).sum::<f64>() / r.len() as f64;
        for ((n, _), (k, f)) in set.iter().zip(&r) {
            println!("{name} B={b} {n}: kept {k:.3} flips {f}");
        }
        println!("{name} B={b} MEAN kept {mean:.3}");
    }
}

#[test]
#[ignore]
fn probe_speech_pans() {
    print_set("pan", &set_pans());
}

#[test]
#[ignore]
fn probe_speech_pan_reverb() {
    print_set("panrev", &set_pan_rev());
}

#[test]
#[ignore]
fn probe_speech_binaural() {
    print_set("bin", &set_bin(true));
}

/// Research dump (ignored): writes each probe scene as raw f32 [mixL, mixR, dirL, dirR] planes
/// to $PROBE_DUMP (a scratch directory) for offline statistics.
#[test]
#[ignore]
fn probe_dump() {
    let dir = std::env::var("PROBE_DUMP").unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let mut all = set_pan_rev();
    all.extend(set_bin(false));
    all.extend(set_pans().into_iter().take(10));
    std::thread::scope(|s| {
        for ch in all.chunks(all.len().div_ceil(12)) {
            let dir = &dir;
            s.spawn(move || {
                for (n, sc) in ch {
                    let (m, d) = sc.build();
                    let mut b = Vec::with_capacity(4 * N * 4);
                    for c in [&m[0], &m[1], &d[0], &d[1]] {
                        for v in c.iter() {
                            b.extend_from_slice(&v.to_le_bytes());
                        }
                    }
                    let f = n.replace([' ', ':'], "_");
                    std::fs::write(format!("{dir}/{f}.f32"), b).unwrap();
                }
            });
        }
    });
}

/// Trace (ignored): `PROBE_SCEN` = a scene name of the probe sets, `PROBE_B` one block size;
/// prints per block (from 0.6 s) the direct voice's band powers (dB) and per band w / e / q / g.
#[test]
#[ignore]
fn probe_trace() {
    let want = std::env::var("PROBE_SCEN").unwrap();
    let mut all = set_pan_rev();
    all.extend(set_bin(true));
    all.extend(set_pans());
    let sc = all.iter().find(|x| x.0 == want).expect("scene").1;
    let b = probe_blocks()[0];
    let (s, d) = sc.build();
    let p = band_power(b, &d);
    let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    for k in 0..s[0].len() / b {
        let (a, e) = (k * b, (k + 1) * b);
        r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
        if a < 28800 {
            continue;
        }
        let u = r.upmixer().unwrap();
        let dg = u.classifier_diag();
        let nb = u.estimates().len();
        let sm = u.slow_mute();
        let mut line = format!(
            "k{k:4} bb fl{:2} lv{:6.1} fr{:.2} slow {} {:5.1} |",
            dg[nb][2],
            dg[nb][4],
            dg[nb][5],
            u8::from(sm.0),
            sm.2
        );
        for (bi, est) in u.estimates().iter().enumerate() {
            line += &format!(
                " {:5.1} w{:.2} e{:.2} q{:.2} g{:.2} f{:.1}|",
                10.0 * p[k][bi].max(1e-30).log10(),
                est.w_keep,
                est.k_e,
                est.k_q,
                est.k_g,
                dg[bi][5]
            );
        }
        println!("{line}");
    }
}

// ---------------------------------------------------------------------------------------
// Gated tests (D-195). Every assertion prints what it checks.
// ---------------------------------------------------------------------------------------

/// Pre-D-195 kept share of a probe scene (tests/data/speech_pre.txt).
fn pre(b: usize, set: &str, name: &str) -> f64 {
    include_str!("data/speech_pre.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f[0].parse::<usize>().ok()? == b && f[1] == set && f[2] == name)
                .then(|| f[3].parse().unwrap())
        })
        .unwrap_or_else(|| panic!("no pre value for B={b} {set} {name}"))
}

/// (a) + (b): centred and amplitude-panned dry voices (two speakers, cp / lin / x3d laws,
/// az -90..90) are relocated: kept <= 0.02.
#[test]
fn speech_pans_relocated() {
    let set = set_pans();
    let sc: Vec<Scene> = set.iter().map(|x| x.1).collect();
    let mut fails = Vec::new();
    for &b in &BLOCKS {
        let r = measure_all(b, &sc);
        let worst = r.iter().map(|x| x.0).fold(0.0f64, f64::max);
        println!("B={b}: worst kept {worst:.3}");
        for ((n, _), (k, _)) in set.iter().zip(&r) {
            if *k > 0.02 {
                fails.push(format!("B={b} {n}: {k:.3}"));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// Kept-share limit of a pan + reverb cell where the slow raw mute (D-195) must relocate, else
/// None: hard / near-hard pans (x3d 90, lin 75: other channel silent / -21 dB) with a diffuse
/// reverb at DRR +12 (any pre-delay) or +6 (pre-delay >= 5 ms), or same-position ERs + tail
/// with pre-delay >= 5 ms (any DRR): <= 0.1; the second speaker (f0 210 Hz) at DRR +12 with a
/// diffuse reverb: <= 0.15 (B = 256: 0.105).
fn slow_limit(n: &str) -> Option<f64> {
    let female = n.starts_with("f0 210 ");
    let n = n.trim_start_matches("f0 210 ");
    if !(n.starts_with("X3d 90 ") || n.starts_with("Lin 75 ")) || n.contains("bed") {
        return None;
    }
    let early = n.contains("pre0 ");
    let diffuse = n.contains("Diffuse") && (n.contains("drr12") || (n.contains("drr6") && !early));
    let same = n.contains("SamePos") && !early;
    match (female, diffuse, same) {
        (false, true, _) | (false, _, true) => Some(0.1),
        (true, true, _) if n.contains("drr12") => Some(0.15),
        _ => None,
    }
}

/// (c): panned voices with their own stereo reverb or an ambience bed. In the slow-mute region
/// (`slow_limit`) kept <= 0.1 / 0.15 (pre-change up to 0.85); every cell <= its pre-change value
/// + 0.02 (no cell moves toward keep). Region and overall means printed.
#[test]
fn speech_pan_reverb_relocated() {
    let set = set_pan_rev();
    let sc: Vec<Scene> = set.iter().map(|x| x.1).collect();
    let mut fails = Vec::new();
    for &b in &BLOCKS {
        let r = measure_all(b, &sc);
        let (mut reg, mut nreg, mut all) = (0.0f64, 0usize, 0.0f64);
        for ((n, _), (k, f)) in set.iter().zip(&r) {
            let p = pre(b, "panrev", n);
            all += k;
            if let Some(lim) = slow_limit(n) {
                reg += k;
                nreg += 1;
                if *k > lim {
                    fails.push(format!("B={b} {n}: {k:.3} (> {lim}, pre {p:.3})"));
                }
            }
            if *k > p + 0.02 {
                fails.push(format!("B={b} {n}: {k:.3} (pre {p:.3} + 0.02)"));
            }
            println!("B={b} {n}: kept {k:.3} (pre {p:.3}) flips {f}");
        }
        println!(
            "B={b}: slow-mute region mean {:.3} ({nreg} cells), all mean {:.3}",
            reg / nreg.max(1) as f64,
            all / r.len() as f64
        );
    }
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// (d): KEMAR-binaural voices (22 azimuths off the median plane, el -30 / 0 / 30, dry, with
/// reverb DRR +12..0, over a bed, a second speaker) stay kept: every cell >= its pre-change
/// value - 0.02 (D-028: the change may only move toward keep); lateral (|az| >= 30 from the
/// median plane) dry cells >= 0.95.
#[test]
fn speech_binaural_kept() {
    let set = set_bin(true);
    let sc: Vec<Scene> = set.iter().map(|x| x.1).collect();
    let mut fails = Vec::new();
    for &b in &BLOCKS {
        let r = measure_all(b, &sc);
        let mut worst = (1.0f64, String::new());
        for ((n, s), (k, _)) in set.iter().zip(&r) {
            let p = pre(b, "bin", n);
            if *k < worst.0 {
                worst = (*k, n.clone());
            }
            if *k < p - 0.02 {
                fails.push(format!("B={b} {n}: {k:.3} (pre {p:.3} - 0.02)"));
            }
            if let Place::Bin(az, _) = s.place {
                let off = (az.rem_euclid(180.0)).min(180.0 - az.rem_euclid(180.0));
                if s.rk.is_none() && s.bed < -90.0 && off >= 30.0 && *k < 0.95 {
                    fails.push(format!("B={b} {n}: {k:.3} (< 0.95, lateral dry)"));
                }
            }
        }
        println!("B={b}: worst kept {:.3} ({})", worst.0, worst.1);
    }
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// Largest slow-mute dominance (dB) over the blocks and the number of blocks with the verdict.
fn slow_stats(b: usize, s: &St) -> (f64, usize) {
    let mut r = Renderer::new(kemar(), FS, cfg(b)).unwrap();
    let (mut ol, mut or) = (vec![0.0f32; b], vec![0.0f32; b]);
    let (mut mx, mut n) = (0.0f64, 0usize);
    for k in 0..s[0].len() / b {
        let (a, e) = (k * b, (k + 1) * b);
        r.process(&[&s[0][a..e], &s[1][a..e]], &mut ol, &mut or);
        let (m, _, db) = r.upmixer().unwrap().slow_mute();
        mx = mx.max(db);
        n += usize::from(m);
    }
    (mx, n)
}

/// Sources for the KEMAR margin survey: two voices, pink noise with the voice's syllable
/// envelope, and 1 / 1.12 kHz narrowband noise (1/3 octave; the low-band share keeps higher
/// narrowband content out) with it.
fn margin_sources(nb: Option<&[f64]>) -> Vec<(String, Vec<f32>)> {
    let (v1, env) = voice(N, 3, 120.0);
    let (v2, _) = voice(N, 11, 210.0);
    let smooth: Vec<f32> = {
        // 15 ms one-pole smoothing of the activity envelope (smooth syllable edges).
        let a = (-1.0 / (0.015 * FS)).exp() as f32;
        let mut y = 0.0f32;
        env.iter()
            .map(|v| {
                y = a * y + (1.0 - a) * v;
                y
            })
            .collect()
    };
    let pk = pink(N, 41);
    let bp = |fc: f64| -> Vec<f32> {
        let mut r1 = Res::default();
        let mut r2 = Res::default();
        let w = noise(N, 43, 1.0);
        w.iter()
            .zip(&smooth)
            .map(|(x, e)| (r2.tick(r1.tick(*x as f64, fc, 0.23 * fc), fc, 0.23 * fc) as f32) * e)
            .collect()
    };
    let env_nb: Option<Vec<f64>> = std::env::var("PROBE_NB")
        .ok()
        .map(|l| l.split(',').map(|f| f.parse().unwrap()).collect());
    if let Some(l) = nb.or(env_nb.as_deref()) {
        return l.iter().map(|f| (format!("nb{f}"), bp(*f))).collect();
    }
    vec![
        ("voice120".into(), v1),
        ("voice210".into(), v2),
        (
            "pink-syll".into(),
            pk.iter().zip(&smooth).map(|(x, e)| x * e).collect(),
        ),
        ("nb1000".into(), bp(1000.0)),
        ("nb1120".into(), bp(1120.0)),
    ]
}

fn binaural_m(x: &[f32], m: usize) -> St {
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let f = |e: usize| -> Vec<f32> {
        let y = hrtf_core::conv::convolve_f64(&xd, &composite(m, e, 1.0));
        y[..x.len()].iter().map(|v| *v as f32).collect()
    };
    [f(0), f(1)]
}

/// KEMAR margin survey over `ms` (measurement indices): every source dry and with a diffuse
/// reverb (pre 2 ms, DRR +6 / 0): (worst dominance, where, cases with a verdict).
fn margin_survey(ms: &[usize], nb: Option<&[f64]>) -> (f64, String, Vec<String>) {
    let src = margin_sources(nb);
    let mut cases = Vec::new();
    for m in ms {
        for (si, _) in src.iter().enumerate() {
            for drr in [99.0, 6.0, 0.0] {
                cases.push((*m, si, drr));
            }
        }
    }
    let out = std::sync::Mutex::new((0.0f64, String::new(), Vec::new()));
    let per = std::sync::Mutex::new(vec![(0.0f64, String::new()); src.len()]);
    let next = std::sync::atomic::AtomicUsize::new(0);
    kemar();
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= cases.len() {
                    break;
                }
                let (m, si, drr) = cases[i];
                let x = &src[si].1;
                let d = binaural_m(x, m);
                let st = if drr > 90.0 {
                    d
                } else {
                    let rv = reverb(x, (0.707, 0.707), pw2(&d), Rk::Diffuse, 2.0, drr, 0.7, 9);
                    mix(&d, &rv, 1.0)
                };
                let (db, n) = slow_stats(256, &st);
                let p = &kemar().set.positions()[m];
                let tag = format!(
                    "{} az{:.0} el{:.0} drr{drr}",
                    src[si].0, p.azimuth_deg, p.elevation_deg
                );
                {
                    let mut p = per.lock().unwrap();
                    if db > p[si].0 {
                        p[si] = (db, tag.clone());
                    }
                }
                let mut o = out.lock().unwrap();
                if db > o.0 {
                    (o.0, o.1) = (db, tag.clone());
                }
                if n > 0 {
                    o.2.push(format!("{tag}: {n} blocks"));
                }
            });
        }
    });
    for (d, t) in per.into_inner().unwrap() {
        println!("  worst {d:.1} dB ({t})");
    }
    out.into_inner().unwrap()
}

/// D-195 safety: the slow raw mute never fires on KEMAR-binaural content (a third of the 710
/// directions plus the median-adjacent and low-elevation ones; voices, pink syllables, 1 / 1.12
/// kHz narrowband; dry and reverberant). Worst dominance printed; gate 17 dB (full survey,
/// `probe_kemar_slow_margin`: 13.0 dB).
/// The verdict is time-domain (independent of B), surveyed at B = 256.
#[test]
fn kemar_slow_mute_never_fires() {
    let pos = kemar().set.positions();
    let ms: Vec<usize> = (0..pos.len())
        .filter(|&m| {
            let p = &pos[m];
            m % 3 == 0 || p.elevation_deg <= -30.0
        })
        .collect();
    let (db, at, hits) = margin_survey(&ms, None);
    println!(
        "{} directions: worst slow-mute dominance {db:.1} dB ({at})",
        ms.len()
    );
    assert!(hits.is_empty(), "{}", hits.join("; "));
}

/// The full survey (all 710 directions), ignored: `cargo test ... probe_kemar_slow_margin`.
#[test]
#[ignore]
fn probe_kemar_slow_margin() {
    let ms: Vec<usize> = (0..kemar().set.len()).collect();
    let (db, at, hits) = margin_survey(&ms, None);
    println!("all directions: worst slow-mute dominance {db:.1} dB ({at}); verdicts: {hits:?}");
}

/// Opus review r1 of D-195 (scene from its probe): a KEMAR-binaural pink burst (250 ms, 2 ms or
/// 30 ms attack, -6 dB re the voice's active power) at az 90 (the voice's side), 120 (rear,
/// same side) and -90, starting 1.2 / 0.8 / 0.4 s before a hard-panned voice with its reverb
/// (x3d 90, diffuse, pre-delay 5 ms, DRR +12) ends, or 50 ms after. The burst's kept share
/// (its own band power, over its duration) with the DEFAULT parameters must be >= the same
/// with the slow raw mute off - 0.05 (fail toward kept, D-028). The opt-in slow mute fails this
/// (kept 0.00-0.03 at az 90 / 120: D-198) and is printed, not gated.
#[test]
fn binaural_burst_during_hard_panned_voice_kept() {
    let (x0, env) = voice(N, 3, 120.0);
    let cut = (48000..N - 4801)
        .find(|&i| env[i] > 0.0 && env[i + 1..i + 4801].iter().all(|v| *v == 0.0))
        .expect("pause")
        + 1;
    let mut x = x0;
    x[cut..].iter_mut().for_each(|v| *v = 0.0);
    let d = pan(&x, 90.0, Law::X3d);
    let rv = reverb(
        &x,
        gains(90.0, Law::X3d),
        pw2(&d),
        Rk::Diffuse,
        5.0,
        12.0,
        0.7,
        10,
    );
    let vs = mix(&d, &rv, 1.0);
    let pact = pw2(&d) / env[..cut].iter().filter(|v| **v > 0.0).count() as f64;
    let len = (0.25 * FS) as usize;
    let pk = pink(len, 77);
    let mut cases = Vec::new();
    for att in [0.002, 0.03] {
        for az in [90.0, 120.0, -90.0] {
            for dms in [-1200.0, -800.0, -400.0, 50.0] {
                let st = (cut as f64 + dms * 1e-3 * FS) as usize;
                if st + len < N {
                    cases.push((att, az, dms, st));
                }
            }
        }
    }
    let fails = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    kemar();
    std::thread::scope(|sc| {
        for _ in 0..12 {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= cases.len() {
                    break;
                }
                let (att, az, dms, st) = cases[i];
                let mut bx = vec![0.0f32; N];
                for n in 0..len {
                    let t = n as f64 / FS;
                    let g = if t < att {
                        0.5 - 0.5 * (PI * t / att).cos()
                    } else {
                        1.0
                    };
                    bx[st + n] = pk[n] * g as f32;
                }
                let bb = binaural(&bx, az, 0.0);
                let g = (pact / (pw2(&bb) / len as f64) * 10f64.powf(-0.6)).sqrt() as f32;
                let bb = bb.map(|c| c.iter().map(|v| v * g).collect::<Vec<f32>>());
                let both = mix(&vs, &bb, 1.0);
                for &b in &BLOCKS {
                    let p = band_power(b, &bb);
                    let (from, to) = (st / b, (st + len) / b);
                    let on = kept(&weights_slow(b, &both, true)[..to], &p[..to], from);
                    let off = kept(&weights_slow(b, &both, false)[..to], &p[..to], from);
                    let def = kept(&weights_default(b, &both)[..to], &p[..to], from);
                    println!(
                        "B={b} att {:.0} ms az {az} {dms:+} ms: kept default {def:.3}, slow mute \
                         off {off:.3}, opt-in on {on:.3}",
                        att * 1e3
                    );
                    if def < off - 0.05 {
                        fails.lock().unwrap().push(format!(
                            "B={b} att {att} az {az} {dms}: {def:.3} < {off:.3} - 0.05"
                        ));
                    }
                }
            });
        }
    });
    let f = fails.into_inner().unwrap();
    assert!(f.is_empty(), "{}", f.join("; "));
}

/// The default parameters (slow raw mute off, D-198) reproduce the pre-D-195 classifier on the
/// whole speech set: every cell's kept share equals its pre-change value (to the 3-decimal table).
#[test]
fn default_matches_pre_d195() {
    let mut fails = Vec::new();
    for (set, tag) in [
        (set_pans(), "pan"),
        (set_pan_rev(), "panrev"),
        (set_bin(true), "bin"),
    ] {
        for &b in &BLOCKS {
            let nt = 12;
            let out = std::sync::Mutex::new(vec![0.0f64; set.len()]);
            let next = std::sync::atomic::AtomicUsize::new(0);
            kemar();
            std::thread::scope(|sc| {
                for _ in 0..nt {
                    sc.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= set.len() {
                            break;
                        }
                        let (s, d) = set[i].1.build();
                        let from = 28800 / b;
                        let k = kept(&weights_default(b, &s), &band_power(b, &d), from);
                        out.lock().unwrap()[i] = k;
                    });
                }
            });
            for ((n, _), k) in set.iter().zip(out.into_inner().unwrap()) {
                let p = pre(b, tag, n);
                if (k - p).abs() > 0.0006 {
                    fails.push(format!("B={b} {tag} {n}: {k:.4} vs pre {p:.3}"));
                }
            }
        }
    }
    println!("{} cells differ", fails.len());
    assert!(fails.is_empty(), "{}", fails.join("; "));
}

/// D-195 narrowband margin (Opus review r1 item b): 1/3-octave KEMAR-binaural noise at 550 /
/// 680 / 850 Hz (the worst fcs of the full survey), every third direction plus every direction
/// at el <= -30 or >= 60, dry and with a diffuse reverb (DRR +6 / 0): the opt-in slow raw mute
/// never fires and its dominance stays >= 3 dB under the 17 dB gate.
#[test]
fn kemar_narrowband_slow_mute_margin() {
    let pos = kemar().set.positions();
    let ms: Vec<usize> = (0..pos.len())
        .filter(|&m| {
            let p = &pos[m];
            m % 3 == 0 || p.elevation_deg <= -30.0 || p.elevation_deg >= 60.0
        })
        .collect();
    let (db, at, hits) = margin_survey(&ms, Some(&[550.0, 680.0, 850.0]));
    println!("{} directions: worst {db:.1} dB ({at})", ms.len());
    assert!(hits.is_empty(), "{}", hits.join("; "));
    assert!(db <= 14.0, "margin < 3 dB: {db:.1} dB ({at})");
}
