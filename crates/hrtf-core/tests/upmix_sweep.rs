//! Diagnostic (ignored): upmix parameter trade-offs. `cargo test --release --test
//! upmix_sweep -- --ignored --nocapture`
mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer, UpmixParams};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

fn mk(b: usize, p: UpmixParams) -> Renderer {
    let mut c = RenderConfig::new(Layout::Stereo, true, b);
    c.upmix_params = p;
    Renderer::new(kemar(), FS, c).unwrap()
}

/// Click leakage before the click (background silent before it), dB re click response.
fn leakage(b: usize, p: UpmixParams) -> f64 {
    let n = b * (48000 / b);
    let mut worst = f64::NEG_INFINITY;
    for k in 0..4 {
        let t = 24000 + (k * 53) % b;
        let blk = t / b * b;
        let mut bl = noise(n, 101, 0.0158);
        let mut br = noise(n, 202, 0.0158);
        bl[blk - 2 * b - 600..t].fill(0.0);
        br[blk - 2 * b - 600..t].fill(0.0);
        let (bo, _) = run(&mut mk(b, p), &[bl.clone(), br.clone()]);
        let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
        bl[t] += 0.5 * phi.cos() as f32;
        br[t] += 0.5 * phi.sin() as f32;
        let (co, _) = run(&mut mk(b, p), &[bl, br]);
        let d: Vec<f32> = co.iter().zip(&bo).map(|(a, c)| a - c).collect();
        worst = worst.max(10.0 * (energy(&d[blk..t]).max(1e-300) / energy(&d[t..t + 600])).log10());
    }
    worst
}

/// Two simultaneous sources: low band (<1.5 kHz) hard left, high band (>4 kHz) hard
/// right. Returns the band azimuth estimates of the last block (low band, high band).
fn separation(b: usize, p: UpmixParams) -> (f64, f64) {
    let n = b * 200;
    let lo = noise(n, 1, 0.3);
    let hi = noise(n, 2, 0.3);
    // crude filters: moving average for low, first difference for high
    let mut lp = vec![0.0f32; n];
    let mut acc = 0.0f32;
    for i in 0..n {
        acc += lo[i] - if i >= 16 { lo[i - 16] } else { 0.0 };
        lp[i] = acc / 16.0 * 3.0;
    }
    let hp: Vec<f32> = (0..n)
        .map(|i| hi[i] - if i > 0 { hi[i - 1] } else { 0.0 })
        .collect();
    let mut r = mk(b, p);
    let _ = run(&mut r, &[lp, hp]);
    let u = r.upmixer().unwrap();
    (u.band_azimuth(1), u.band_azimuth(u.bands() - 2))
}

#[test]
#[ignore]
fn sweep() {
    for &b in &[64usize, 128, 256] {
        for beta in [0.0, 0.25, 0.5, 0.75, 1.0] {
            for nb in [20usize, 8] {
                let p = UpmixParams {
                    band_coupling: beta,
                    num_bands: nb,
                    ..Default::default()
                };
                let (alo, ahi) = separation(b, p);
                println!(
                    "B={b} beta={beta} bands={nb}: click leakage {:.1} dB, separation lo {alo:.0} deg hi {ahi:.0} deg",
                    leakage(b, p)
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Round 3 diagnostics (onset rule, pan curve). `cargo test --release --test upmix_sweep
// -- --ignored --nocapture round3`
// ---------------------------------------------------------------------------------------

fn mk_ns(b: usize, p: UpmixParams) -> Renderer {
    let mut c = cfg_nosplit(Layout::Stereo, true, b);
    c.upmix_params = p;
    Renderer::new(kemar(), FS, c).unwrap()
}

/// Click over -30 dB decorrelated noise; returns (re-steer, old leakage (gap until t),
/// clean leakage (gap until blk+B)), dB re click response, worst over 4 offsets/pans.
fn click_metrics(b: usize, p: UpmixParams) -> (f64, f64, f64) {
    let n = b * (48000 / b);
    let mut w = [f64::NEG_INFINITY; 3];
    for (mode, w) in w.iter_mut().enumerate() {
        for k in 0..4 {
            // Clean metric: click >= 7 samples into its block (some pre-click window).
            let t = if mode == 2 {
                24000 + 7 + (k * 53) % (b - 8)
            } else {
                24000 + (k * 53) % b
            };
            let blk = t / b * b;
            let mut bl = noise(n, 101, 0.0158);
            let mut br = noise(n, 202, 0.0158);
            match mode {
                1 => {
                    bl[blk - 2 * b - 600..t].fill(0.0);
                    br[blk - 2 * b - 600..t].fill(0.0);
                }
                2 => {
                    bl[blk - 2 * b - 600..blk + b].fill(0.0);
                    br[blk - 2 * b - 600..blk + b].fill(0.0);
                }
                _ => {}
            }
            let (bo, bro) = run(&mut mk_ns(b, p), &[bl.clone(), br.clone()]);
            let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
            bl[t] += 0.5 * phi.cos() as f32;
            br[t] += 0.5 * phi.sin() as f32;
            let (co, cro) = run(&mut mk_ns(b, p), &[bl, br]);
            for (y, base) in [(&co, &bo), (&cro, &bro)] {
                let d: Vec<f32> = y.iter().zip(base.iter()).map(|(a, c)| a - c).collect();
                let v = 10.0 * (energy(&d[blk..t]).max(1e-300) / energy(&d[t..t + 600])).log10();
                *w = w.max(v);
            }
        }
    }
    (w[0], w[1], w[2])
}

/// Background power after a loud click (after its response) vs background alone, dB,
/// worst over three windows (as tests/levels.rs smoothing_is_not_a_ducker), B=128.
fn ducking(b: usize, p: UpmixParams) -> f64 {
    let h = kemar();
    let n = b * (51200 / b);
    let bl = noise(n, 101, 0.05);
    let br = noise(n, 202, 0.05);
    let (mut cl, mut cr) = (bl.clone(), br.clone());
    let t = 20000;
    cl[t] += 0.9;
    cr[t] += 0.27;
    let (a0, a1) = run(&mut mk(b, p), &[bl, br]);
    let (c0, c1) = run(&mut mk(b, p), &[cl, cr]);
    let resp = h.set.ir_len() + h.eq_fir.len();
    let mut worst = 0.0f64;
    for (lo_ms, hi_ms) in [(0.0, 20.0), (20.0, 60.0), (60.0, 200.0)] {
        let lo = t + resp + (lo_ms * 48.0) as usize;
        let hi = (t + resp + (hi_ms * 48.0) as usize).min(n);
        let e = |x: &[f32]| energy(&x[lo..hi]);
        let d = 10.0 * ((e(&c0) + e(&c1)) / (e(&a0) + e(&a1))).log10();
        if d.abs() > worst.abs() {
            worst = d;
        }
    }
    worst
}

/// Upmix total power vs DAR (as tests/levels.rs), worst over 3 pans x 9 DARs at block b.
fn dar_worst(b: usize, p: UpmixParams) -> f64 {
    use hrtf_core::levels::*;
    let n = period_for(FS);
    let s = periodic_comb(Shape::pink(), n, FS, 7, NOISE_RMS, (3, 0));
    let al = periodic_comb(Shape::pink(), n, FS, 8, NOISE_RMS, (3, 1));
    let ar = periodic_comb(Shape::pink(), n, FS, 9, NOISE_RMS, (3, 2));
    let mut worst = 0.0f64;
    for &phi in &[0.0f64, 0.4, FRAC_PI_4] {
        for dar in [-100.0f64, -20.0, -10.0, -5.0, 0.0, 5.0, 10.0, 20.0, 100.0] {
            let gd = 10f64.powf(dar / 20.0) / (1.0 + 10f64.powf(dar / 10.0)).sqrt();
            let ga = 1.0 / (1.0 + 10f64.powf(dar / 10.0)).sqrt();
            let l: Vec<f32> = (0..n)
                .map(|i| (gd * phi.cos() * s[i] as f64 + ga * al[i] as f64) as f32)
                .collect();
            let r: Vec<f32> = (0..n)
                .map(|i| (gd * phi.sin() * s[i] as f64 + ga * ar[i] as f64) as f32)
                .collect();
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.upmix_params = p;
            let (o, rf) = powers(kemar(), c, &[l, r]).unwrap();
            let t = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
            if t.abs() > worst.abs() {
                worst = t;
            }
        }
    }
    worst
}

/// Decorrelated pink level (L, R) through the default (split) upmix at block b.
fn pink_level(b: usize, p: UpmixParams) -> [f64; 2] {
    use hrtf_core::levels::*;
    let n = period_for(FS);
    let ins = make_inputs(
        Layout::Stereo,
        Shape::pink(),
        Coherence::Decorrelated,
        n,
        FS,
    );
    let mut c = RenderConfig::new(Layout::Stereo, true, b);
    c.upmix_params = p;
    level_db(kemar(), c, &ins).unwrap()
}

#[test]
#[ignore]
fn round3_onset_sweep() {
    let cases: Vec<(f64, f64)> = vec![
        (0.0, 1.0),
        (2.0, 2.0),
        (3.0, 3.0),
        (4.0, 3.0),
        (4.0, 4.0),
        (6.0, 3.0),
        (6.0, 6.0),
        (10.0, 10.0),
    ];
    for (on, ramp) in cases {
        let p = UpmixParams {
            onset_db: on,
            onset_ramp_db: ramp,
            ..Default::default()
        };
        let mut row = format!("onset {on} ramp {ramp}:");
        for &b in &[64usize, 128, 256] {
            let (rs, old, clean) = click_metrics(b, p);
            let pk = pink_level(b, p);
            let (lo, hi) = separation(b, p);
            row += &format!(
                "\n  B={b}: clean leak {clean:.1} old leak {old:.1} re-steer {rs:.1} | pink {:+.3}/{:+.3} | DAR worst {:+.2} | duck {:+.3} | sep lo {lo:.0} hi {hi:.0}",
                pk[0], pk[1], dar_worst(b, p), ducking(b, p)
            );
        }
        println!("{row}");
    }
}

/// Fraction of blocks where the onset rule fires (t > 0) and mean blend, on stationary
/// signals, plus the two-source separation averaged over all blocks.
#[test]
#[ignore]
fn round3_onset_false_triggers() {
    use hrtf_core::levels::*;
    let n = period_for(FS);
    let sigs: Vec<(&str, Vec<Vec<f32>>)> = vec![
        ("white decorr", vec![noise(n, 1, 0.1), noise(n, 2, 0.1)]),
        (
            "pink decorr",
            make_inputs(
                Layout::Stereo,
                Shape::pink(),
                Coherence::Decorrelated,
                n,
                FS,
            ),
        ),
        (
            "pink L=R",
            make_inputs(Layout::Stereo, Shape::pink(), Coherence::InPhase, n, FS),
        ),
        (
            "oct 125 L=R",
            make_inputs(
                Layout::Stereo,
                Shape::octave(125.0),
                Coherence::InPhase,
                n,
                FS,
            ),
        ),
        (
            "oct 1k decorr",
            make_inputs(
                Layout::Stereo,
                Shape::octave(1000.0),
                Coherence::Decorrelated,
                n,
                FS,
            ),
        ),
    ];
    for on in [2.0f64, 3.0, 4.0, 6.0] {
        let p = UpmixParams {
            onset_db: on,
            onset_ramp_db: 3.0,
            ..Default::default()
        };
        for &b in &[64usize, 128, 256] {
            let mut row = format!("onset {on} B={b}:");
            for (name, ins) in &sigs {
                let mut r = mk(b, p);
                let (mut fired, mut sum, mut cnt, mut mx) = (0usize, 0.0f64, 0usize, 0.0f32);
                let mut ol = vec![0.0; b];
                let mut or = vec![0.0; b];
                for k in 0..n / b {
                    let refs: Vec<&[f32]> = ins.iter().map(|x| &x[k * b..(k + 1) * b]).collect();
                    r.process(&refs, &mut ol, &mut or);
                    if k < 16 {
                        continue;
                    }
                    let t = r.upmixer().unwrap().onset_blend();
                    cnt += 1;
                    sum += t as f64;
                    mx = mx.max(t);
                    if t > 0.0 {
                        fired += 1;
                    }
                }
                row += &format!(
                    " | {name}: {:.1}% mean {:.4} max {:.2}",
                    100.0 * fired as f64 / cnt as f64,
                    sum / cnt as f64,
                    mx
                );
            }
            println!("{row}");
        }
    }
}

/// Cost of false onset triggers in steady state: two simultaneous band-disjoint sources
/// (left-only / right-only octave noises). Output difference vs onset off (dB re output)
/// and firing rate.
#[test]
#[ignore]
fn round3_onset_two_source_cost() {
    use hrtf_core::levels::*;
    let n = period_for(FS);
    let pairs = [
        (1000.0, 6000.0),
        (500.0, 2000.0),
        (2000.0, 8000.0),
        (250.0, 4000.0),
    ];
    for (fa, fb) in pairs {
        let a = periodic(Shape::octave(fa), n, FS, 11, NOISE_RMS);
        let bb = periodic(Shape::octave(fb), n, FS, 12, NOISE_RMS);
        let ins = vec![a, bb];
        for &b in &[64usize, 128, 256] {
            let off = UpmixParams {
                onset_db: 0.0,
                ..Default::default()
            };
            let (r0l, r0r) = render_steady(&mut mk(b, off), &ins);
            let mut row = format!("oct {fa} L + oct {fb} R, B={b}:");
            for on in [2.0f64, 3.0, 4.0, 6.0] {
                let p = UpmixParams {
                    onset_db: on,
                    onset_ramp_db: 3.0,
                    ..Default::default()
                };
                let mut r = mk(b, p);
                let (yl, yr) = render_steady(&mut r, &ins);
                let d: f64 = yl
                    .iter()
                    .zip(&r0l)
                    .chain(yr.iter().zip(&r0r))
                    .map(|(x, y)| ((x - y) as f64).powi(2))
                    .sum();
                let e: f64 = r0l.iter().chain(&r0r).map(|x| (*x as f64).powi(2)).sum();
                // firing rate over one more period
                let mut fired = 0;
                let mut ol = vec![0.0; b];
                let mut or = vec![0.0; b];
                for k in 0..n / b {
                    let refs: Vec<&[f32]> = ins.iter().map(|x| &x[k * b..(k + 1) * b]).collect();
                    r.process(&refs, &mut ol, &mut or);
                    if r.upmixer().unwrap().onset_blend() > 0.0 {
                        fired += 1;
                    }
                }
                row += &format!(
                    " | {on} dB: diff {:.1} dB, fired {:.1}%",
                    10.0 * (d.max(1e-300) / e).log10(),
                    100.0 * fired as f64 / (n / b) as f64
                );
            }
            println!("{row}");
        }
    }
}

/// Clean leakage (background silent from blk-2B-600 to blk+B) vs click amplitude.
fn leak_clean_amp(b: usize, p: UpmixParams, amp: f32) -> f64 {
    let n = b * (48000 / b);
    let mut worst = f64::NEG_INFINITY;
    for k in 0..4 {
        let t = 24000 + 7 + (k * 53) % (b - 8);
        let blk = t / b * b;
        let mut bl = noise(n, 101, 0.0158);
        let mut br = noise(n, 202, 0.0158);
        bl[blk - 2 * b - 600..blk + b].fill(0.0);
        br[blk - 2 * b - 600..blk + b].fill(0.0);
        let (bo, bro) = run(&mut mk_ns(b, p), &[bl.clone(), br.clone()]);
        let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
        bl[t] += amp * phi.cos() as f32;
        br[t] += amp * phi.sin() as f32;
        let (co, cro) = run(&mut mk_ns(b, p), &[bl, br]);
        for (y, base) in [(&co, &bo), (&cro, &bro)] {
            let d: Vec<f32> = y.iter().zip(base.iter()).map(|(a, c)| a - c).collect();
            worst =
                worst.max(10.0 * (energy(&d[blk..t]).max(1e-300) / energy(&d[t..t + 600])).log10());
        }
    }
    worst
}

#[test]
#[ignore]
fn round3_onset_vs_click_level() {
    for (on, ramp) in [(0.0, 1.0), (3.0, 3.0), (4.0, 3.0), (4.0, 4.0), (5.0, 3.0)] {
        let p = UpmixParams {
            onset_db: on,
            onset_ramp_db: ramp,
            ..Default::default()
        };
        for &b in &[64usize, 128, 256] {
            let mut row = format!("onset {on}/{ramp} B={b}:");
            for amp in [0.5f32, 0.2, 0.1, 0.05, 0.03, 0.02] {
                row += &format!(" amp {amp}: {:.1}", leak_clean_amp(b, p, amp));
            }
            println!("{row}");
        }
    }
}

/// Clean leakage re click AND re the background's own output power over the same window,
/// and the onset blend in the click block.
fn leak_clean_detail(b: usize, p: UpmixParams, amp: f32) -> (f64, f64, f32) {
    let n = b * (48000 / b);
    let (mut wc, mut wb, mut tmin) = (f64::NEG_INFINITY, f64::NEG_INFINITY, 1.0f32);
    for k in 0..4 {
        let t = 24000 + 7 + (k * 53) % (b - 8);
        let blk = t / b * b;
        let g0 = blk - 2 * b - 600;
        let mut bl = noise(n, 101, 0.0158);
        let mut br = noise(n, 202, 0.0158);
        bl[g0..blk + b].fill(0.0);
        br[g0..blk + b].fill(0.0);
        let (bo, bro) = run(&mut mk_ns(b, p), &[bl.clone(), br.clone()]);
        let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
        bl[t] += amp * phi.cos() as f32;
        br[t] += amp * phi.sin() as f32;
        let mut r = mk_ns(b, p);
        let mut co = vec![0.0f32; n];
        let mut cro = vec![0.0f32; n];
        for kb in 0..n / b {
            let (lo, hi) = (kb * b, (kb + 1) * b);
            r.process(
                &[&bl[lo..hi], &br[lo..hi]],
                &mut co[lo..hi],
                &mut cro[lo..hi],
            );
            if lo == blk {
                tmin = tmin.min(r.upmixer().unwrap().onset_blend());
            }
        }
        for (y, base) in [(&co, &bo), (&cro, &bro)] {
            let d: Vec<f32> = y.iter().zip(base.iter()).map(|(a, c)| a - c).collect();
            let pre = energy(&d[blk..t]).max(1e-300);
            wc = wc.max(10.0 * (pre / energy(&d[t..t + 600])).log10());
            let pbg = energy(&base[4000..g0 - 1000]) / (g0 - 5000) as f64;
            wb = wb.max(10.0 * (pre / (pbg * (t - blk) as f64)).log10());
        }
    }
    (wc, wb, tmin)
}

#[test]
#[ignore]
fn round3_onset_detail() {
    for (on, ramp) in [(0.0, 1.0), (2.0, 2.0), (3.0, 3.0), (4.0, 3.0)] {
        let p = UpmixParams {
            onset_db: on,
            onset_ramp_db: ramp,
            ..Default::default()
        };
        for &b in &[64usize, 128, 256] {
            let mut row = format!("onset {on}/{ramp} B={b}:");
            for amp in [1.0f32, 0.5, 0.3, 0.2, 0.15, 0.1, 0.05] {
                let (c, bg, t) = leak_clean_detail(b, p, amp);
                row += &format!(" | {amp}: {c:.1} re click, {bg:.1} re bg, t {t:.2}");
            }
            println!("{row}");
        }
    }
}

/// Moving-pan sine (hard L -> hard R over 2 s), default renderer: (flat, weighted)
/// spurious, worst ear.
fn moving_spurious(b: usize, p: UpmixParams) -> (f64, f64) {
    use std::f64::consts::PI;
    let f0 = 1000.0;
    let n = 96000 / b * b;
    let mut l = vec![0.0f32; n];
    let mut r = vec![0.0f32; n];
    for i in 0..n {
        let phi = FRAC_PI_2 * (i as f64 / (2.0 * FS)).min(1.0);
        let v = 0.5 * (2.0 * PI * f0 * i as f64 / FS).sin();
        l[i] = (v * phi.cos()) as f32;
        r[i] = (v * phi.sin()) as f32;
    }
    let (ol, or) = run(&mut mk(b, p), &[l, r]);
    let (mut fl, mut wt) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for y in [&ol, &or] {
        fl = fl.max(spurious_db(&y[8192..], f0, 25.0));
        wt = wt.max(spurious_db(&weight_200_12k(y)[8192..], f0, 25.0));
    }
    (fl, wt)
}

#[test]
#[ignore]
fn round3_pan_curve() {
    use hrtf_core::levels::*;
    let p = UpmixParams::default();
    let mut row = String::from("moving-pan spurious flat (weighted):");
    for &b in &[64usize, 128, 256] {
        let (f, w) = moving_spurious(b, p);
        row += &format!(" B={b} {f:.1} ({w:.1})");
    }
    println!("{row}");
    // Static pink panned to on-grid / mid-cell azimuths: total power re plain playback.
    let n = period_for(FS);
    let s = periodic_comb(Shape::pink(), n, FS, 7, NOISE_RMS, (1, 0));
    for &b in &[64usize, 128, 256] {
        let mut row = format!("static pink level B={b} (nosplit):");
        for th in [0.0f64, 1.25, 2.5, 3.75, 22.5, 47.5, 66.25, 67.5, 87.5, 90.0] {
            let phi = FRAC_PI_4 * (1.0 - th / 90.0);
            let l: Vec<f32> = s.iter().map(|v| v * phi.cos() as f32).collect();
            let r: Vec<f32> = s.iter().map(|v| v * phi.sin() as f32).collect();
            let (o, rf) = powers(kemar(), cfg_nosplit(Layout::Stereo, true, b), &[l, r]).unwrap();
            row += &format!(
                " {th}: {:+.2}",
                10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10()
            );
        }
        println!("{row}");
    }
    // In-cell level ripple of narrow bands (one 5 deg cell, 0..5 deg, nosplit, B=128).
    for (name, sh) in [
        ("oct 1 kHz", Shape::octave(1000.0)),
        ("oct 4 kHz", Shape::octave(4000.0)),
        ("oct 8 kHz", Shape::octave(8000.0)),
        ("white", Shape::white()),
    ] {
        let s = periodic_comb(sh, n, FS, 7, NOISE_RMS, (1, 0));
        let mut row = format!("in-cell level {name}:");
        let (mut mn, mut mx) = (f64::MAX, f64::MIN);
        for th in [
            40.0f64, 40.625, 41.25, 41.875, 42.5, 43.125, 43.75, 44.375, 45.0,
        ] {
            let phi = FRAC_PI_4 * (1.0 - th / 90.0);
            let l: Vec<f32> = s.iter().map(|v| v * phi.cos() as f32).collect();
            let r: Vec<f32> = s.iter().map(|v| v * phi.sin() as f32).collect();
            let (o, rf) = powers(kemar(), cfg_nosplit(Layout::Stereo, true, 128), &[l, r]).unwrap();
            let d = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
            mn = mn.min(d);
            mx = mx.max(d);
            row += &format!(" {th}: {d:+.2}");
        }
        println!("{row} | ripple {:.2} dB", mx - mn);
    }
    for &b in &[64usize, 128, 256] {
        let pk = pink_level(b, p);
        println!(
            "B={b}: DAR worst {:+.2} dB, decorrelated pink {:+.3}/{:+.3}",
            dar_worst(b, p),
            pk[0],
            pk[1]
        );
    }
}

/// Why decorrelated pink through the upmix differs L vs R at B=64: swap the channels and
/// change the noise seeds (realisation dependence vs a handedness defect), and vary the
/// smoothing time (estimator-noise bias).
#[test]
#[ignore]
fn round3_pink_lr_asymmetry() {
    use hrtf_core::levels::*;
    let n = period_for(FS);
    for &b in &[64usize, 128, 256] {
        for sm in [20.0f64, 40.0, 80.0] {
            let p = UpmixParams {
                smoothing_ms: sm,
                ..Default::default()
            };
            let mut row = format!("B={b} smoothing {sm} ms:");
            for seed in [1000u64, 7, 99] {
                let l = periodic_comb(Shape::pink(), n, FS, seed, NOISE_RMS, (2, 0));
                let r = periodic_comb(Shape::pink(), n, FS, seed + 17, NOISE_RMS, (2, 1));
                let mut c = RenderConfig::new(Layout::Stereo, true, b);
                c.upmix_params = p;
                let d = level_db(kemar(), c, &[l.clone(), r.clone()]).unwrap();
                let s = level_db(kemar(), c, &[r, l]).unwrap();
                row += &format!(
                    " | seed {seed}: L/R {:+.2}/{:+.2}, swapped {:+.2}/{:+.2}",
                    d[0], d[1], s[0], s[1]
                );
            }
            println!("{row}");
        }
    }
}

/// D-022 correction: share of the DF EQ in the M2-prep click leakage and pan spurious.
/// Clean leakage with the onset rule OFF (per-bin gain variation present), EQ on vs off;
/// moving-pan spurious (flat / weighted), EQ on vs off.
#[test]
#[ignore]
fn round3_d022_causes() {
    let mut no_eq = kemar().clone();
    no_eq.eq_fir = vec![1.0];
    let off = UpmixParams {
        onset_db: 0.0,
        ..Default::default()
    };
    for (name, h) in [("EQ on", kemar()), ("EQ off", &no_eq)] {
        let mut row = format!("{name}:");
        for &b in &[64usize, 128, 256] {
            let mk2 = |split: bool| {
                let mut c = if split {
                    RenderConfig::new(Layout::Stereo, true, b)
                } else {
                    cfg_nosplit(Layout::Stereo, true, b)
                };
                c.upmix_params = off;
                Renderer::new(h, FS, c).unwrap()
            };
            let n = b * (48000 / b);
            let mut worst = f64::NEG_INFINITY;
            for k in 0..4 {
                let t = 24000 + 7 + (k * 53) % (b - 8);
                let blk = t / b * b;
                let mut bl = noise(n, 101, 0.0158);
                let mut br = noise(n, 202, 0.0158);
                bl[blk - 2 * b - 600..blk + b].fill(0.0);
                br[blk - 2 * b - 600..blk + b].fill(0.0);
                let (bo, bro) = run(&mut mk2(false), &[bl.clone(), br.clone()]);
                let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
                bl[t] += 0.5 * phi.cos() as f32;
                br[t] += 0.5 * phi.sin() as f32;
                let (co, cro) = run(&mut mk2(false), &[bl, br]);
                for (y, base) in [(&co, &bo), (&cro, &bro)] {
                    let d: Vec<f32> = y.iter().zip(base.iter()).map(|(a, c)| a - c).collect();
                    worst = worst.max(
                        10.0 * (energy(&d[blk..t]).max(1e-300) / energy(&d[t..t + 600])).log10(),
                    );
                }
            }
            // moving pan, default (split) renderer, onset rule as default
            use std::f64::consts::PI;
            let nn = 96000 / b * b;
            let (mut l, mut r) = (vec![0.0f32; nn], vec![0.0f32; nn]);
            for i in 0..nn {
                let phi = FRAC_PI_2 * (i as f64 / (2.0 * FS)).min(1.0);
                let v = 0.5 * (2.0 * PI * 1000.0 * i as f64 / FS).sin();
                l[i] = (v * phi.cos()) as f32;
                r[i] = (v * phi.sin()) as f32;
            }
            let mut c = RenderConfig::new(Layout::Stereo, true, b);
            c.upmix_params = UpmixParams::default();
            let (ol, or) = run(&mut Renderer::new(h, FS, c).unwrap(), &[l, r]);
            let (mut fl, mut wt) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for y in [&ol, &or] {
                fl = fl.max(spurious_db(&y[8192..], 1000.0, 25.0));
                wt = wt.max(spurious_db(&weight_200_12k(y)[8192..], 1000.0, 25.0));
            }
            row += &format!(" | B={b}: clean leak (rule off) {worst:.1}, pan spurious flat {fl:.1} weighted {wt:.1}");
        }
        println!("{row}");
    }
}
