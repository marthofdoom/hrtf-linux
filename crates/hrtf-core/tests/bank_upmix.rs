//! D-140 COPY: `upmix.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! Stereo upmix prototype: exactness for single panned sources, ITD/ILD signs,
//! moving-pan discontinuity, and click/transient integrity (pre-echo).
mod common;
use common::*;
use hrtf_core::{Layout, RenderConfig, Renderer};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

/// Upmix renderer WITHOUT the LF split (exactness tests compare against pure
/// convolutions; the split is LTI and tested in tests/levels.rs).
fn upmixer(b: usize) -> Renderer {
    Renderer::new(kemar(), FS, bank_nosplit(Layout::Stereo, true, b)).unwrap()
}

/// Default upmix renderer (LF split on).
fn upmixer_default(b: usize) -> Renderer {
    Renderer::new(kemar(), FS, bank_cfg(Layout::Stereo, true, b)).unwrap()
}

/// Calibration gain of the upmix grid source at measurement `m`.
fn grid_gain(r: &Renderer, m: usize) -> f64 {
    r.info()
        .sources
        .iter()
        .find(|s| s.measurement == m && s.label.starts_with("grid"))
        .map(|s| s.gain)
        .expect("grid source")
}

fn rel_err(y: &[f32], want: &[f64]) -> f64 {
    let e: f64 = y
        .iter()
        .zip(want)
        .map(|(a, b)| (*a as f64 - b).powi(2))
        .sum();
    let s: f64 = want.iter().map(|v| v * v).sum();
    10.0 * (e / s).log10()
}

/// A single constant-power-panned source is rendered EXACTLY as a plain convolution
/// with the (calibrated, equalised) HRIR of its estimated grid direction (gains flat
/// across bins).
#[test]
fn single_panned_source_is_exact_convolution() {
    let set = &kemar().set;
    for &b in &[64usize, 128, 256] {
        // phi = 0 (hard left -> +90), pi/4 (centre -> 0), pi/2 (hard right -> -90), and the
        // pan angles whose image (D-240 pan image law, default `pan_center`) is +45 / -20 deg,
        // on the 5° grid.
        let pc = hrtf_core::UpmixParams::default().pan_center;
        let phi_of = |az: f64| FRAC_PI_4 * (1.0 - hrtf_core::spatial::pan_image_inv(az / 90.0, pc));
        for (phi, az) in [
            (0.0, 90.0),
            (FRAC_PI_4, 0.0),
            (FRAC_PI_2, -90.0),
            (phi_of(45.0), 45.0),
            (phi_of(-20.0), -20.0),
        ] {
            let n = b * 64;
            let s = noise(n, 5, 0.5);
            let (gl, gr) = (phi.cos() as f32, phi.sin() as f32);
            let l: Vec<f32> = s.iter().map(|v| v * gl).collect();
            let r: Vec<f32> = s.iter().map(|v| v * gr).collect();
            let mut up = upmixer(b);
            let (ol, or) = run(&mut up, &[l, r]);
            let m = set.nearest(az, 0.0);
            let g = grid_gain(&up, m);
            for (ear, y) in [&ol, &or].into_iter().enumerate() {
                // s_direct = w * g^T x = s (|g| = 1, w = 1)
                let mut want = vec![0.0; n];
                conv_add(&s, &composite(m, ear, g), &mut want);
                let e = rel_err(y, &want);
                assert!(e < -100.0, "B={b} phi={phi:.3} ear{ear}: rel err {e:.1} dB");
            }
        }
    }
}

/// Left-panned content: left ear louder AND earlier (ILD and ITD signs).
#[test]
fn itd_ild_signs() {
    for (phi, left) in [(0.3f64, true), (1.27f64, false)] {
        let b = 128;
        let n = b * 64;
        let s = noise(n, 9, 0.5);
        let l: Vec<f32> = s.iter().map(|v| v * phi.cos() as f32).collect();
        let r: Vec<f32> = s.iter().map(|v| v * phi.sin() as f32).collect();
        let mut up = upmixer_default(b);
        let (ol, or) = run(&mut up, &[l, r]);
        let (el, er) = (energy(&ol[4096..]), energy(&or[4096..]));
        let lag = itd_lag(&ol[4096..], &or[4096..], 48);
        println!(
            "phi {phi}: ILD {:.1} dB, ITD lag {lag} samples",
            10.0 * (el / er).log10()
        );
        if left {
            assert!(el > er && lag > 0);
        } else {
            assert!(er > el && lag < 0);
        }
    }
}

/// 1 kHz sine whose pan moves hard left -> hard right over 2 s (and, report-only, a
/// "mouse flick" sweep L -> R in 100 ms then held). Output must stay a clean (slowly
/// modulated) sine. Gains are piecewise constant per block, so a moving pan is a gain
/// staircase: the gates below are the measured prototype limits (see DESIGN.md).
#[test]
fn moving_pan_sine_has_no_discontinuities() {
    let f0 = 1000.0;
    for (sweep_s, gate) in [(2.0f64, true), (0.1, false)] {
        for &b in &[64usize, 128, 256] {
            let n = 96000 / b * b;
            let mut l = vec![0.0f32; n];
            let mut r = vec![0.0f32; n];
            let ns = sweep_s * FS;
            for i in 0..n {
                let phi = FRAC_PI_2 * (i as f64 / ns).min(1.0);
                let v = 0.5 * (2.0 * PI * f0 * i as f64 / FS).sin();
                l[i] = (v * phi.cos()) as f32;
                r[i] = (v * phi.sin()) as f32;
            }
            let mut up = upmixer_default(b);
            let (ol, or) = run(&mut up, &[l, r]);
            let (mut worst_sp, mut worst_w) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            // Start-up transient of the convolution + EQ; the flick (4800 samples) must stay
            // inside the measured range, so it uses the M1 skip.
            let skip = if gate { 8192 } else { 2048 };
            for (ear, y) in [&ol, &or].into_iter().enumerate() {
                // Weighted (causal 200 Hz-12 kHz) before the skip so the filters settle.
                let spw = spurious_db(&weight_200_12k(y)[skip..], f0, 25.0);
                let y = &y[skip..];
                let sp = spurious_db(y, f0, 25.0);
                // Second difference: block-boundary spikes vs the in-block maximum.
                let mut at_edge = 0.0f64;
                let mut inner = 0.0f64;
                for i in 2..y.len() {
                    let d2 = (y[i] as f64 - 2.0 * y[i - 1] as f64 + y[i - 2] as f64).abs();
                    let pos = (i + skip) % b;
                    if pos <= 1 {
                        at_edge = at_edge.max(d2);
                    } else {
                        inner = inner.max(d2);
                    }
                }
                let ratio = at_edge / inner;
                println!(
                    "sweep {sweep_s} s B={b} ear{ear}: spurious {sp:.1} dB (weighted 200 Hz-12 kHz {spw:.1} dB), edge/inner d2 ratio {ratio:.3}"
                );
                worst_sp = worst_sp.max(sp);
                worst_w = worst_w.max(spw);
                if gate {
                    assert!(
                        ratio < 1.15,
                        "B={b} ear{ear}: block-edge d2 ratio {ratio:.3}"
                    );
                }
            }
            if gate {
                // D-022: -45 -> -38 dB (flat; measured -42.8/-42.8/-39.3 at B=64/128/256
                // in M2-prep, -44.8/-46.6/-38.7 with the smoothstep pan, D-032; M1
                // -55.6/-54.5/-48.5). Kept as is: it mostly measures the DF EQ's lift of
                // sub-200 Hz / >12 kHz modulation products.
                assert!(worst_sp < -38.0, "B={b}: spurious {worst_sp:.1} dB");
                // D-032: weighted gate, measured -54.3/-49.5/-43.9 dB, ~3 dB margin.
                let gw = match b {
                    64 => -51.0,
                    128 => -46.5,
                    _ => -41.0,
                };
                assert!(
                    worst_w < gw,
                    "B={b}: weighted spurious {worst_w:.1} dB (gate {gw})"
                );
            }
        }
    }
}

/// Clicks cycling left / centre / right. Each click must come out as the plain HRIR
/// response of its direction (not smeared), with nothing before the click.
#[test]
fn click_train_is_sharp_and_correctly_placed() {
    let set = &kemar().set;
    for &b in &[64usize, 128, 256] {
        let n = b * (96000 / b);
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        let pans = [(0.0, 90.0), (FRAC_PI_4, 0.0), (FRAC_PI_2, -90.0)];
        let mut clicks = vec![];
        for k in 0..7 {
            let t = 4800 + k * 12000 + (k * 53) % b;
            // 12000 samples spacing > HRIR + EQ length (~10000): responses do not overlap.
            let (phi, az): (f64, f64) = pans[k % 3];
            l[t] = 0.5 * phi.cos() as f32;
            r[t] = 0.5 * phi.sin() as f32;
            clicks.push((t, az));
        }
        let mut up = upmixer(b);
        let (ol, or) = run(&mut up, &[l, r]);
        for &(t, az) in &clicks {
            let m = set.nearest(az, 0.0);
            let g = grid_gain(&up, m);
            for (ear, y) in [&ol, &or].into_iter().enumerate() {
                let h = composite(m, ear, g);
                let seg = &y[t..t + h.len() + 2 * b];
                let want: Vec<f64> = (0..seg.len())
                    .map(|i| if i < h.len() { 0.5 * h[i] } else { 0.0 })
                    .collect();
                let e = rel_err(seg, &want);
                let pre = energy(&y[t - 2 * b..t]);
                let post = energy(seg);
                let pre_db = 10.0 * (pre.max(1e-300) / post).log10();
                // Not bit-exact: the covariance smoother still holds a ~-55 dB remnant of
                // the previous click (250 ms earlier), which nudges the estimate.
                // D-022: -80 -> -75 dB (level-preserving split, measured -78).
                assert!(e < -75.0, "B={b} click {t} az {az} ear{ear}: err {e:.1} dB");
                // D-022: f32 floor of HRIR+EQ cascade (measured -119.7).
                assert!(pre_db < -115.0, "B={b} click {t}: pre-echo {pre_db:.1} dB");
            }
        }
    }
}

/// Harder case: one click over decorrelated stereo background noise (-30 dB) so the
/// per-bin gains are NOT flat. Each click is rendered separately and compared with the
/// background-only render (the system has IIR memory, so one click per render):
/// * causality: output before the click's block is bit-identical;
/// * "re-steer": change in [block start, click) relative to the click response, with the
///   background continuous. The loud click captures its block's estimates, so up to B
///   samples of BACKGROUND before it are re-panned toward the click. Bounded by the
///   background level.
/// * "leakage" (clean metric, round 3): the background is silent from 2B+600 samples
///   before the click's block to the END of that block, so the baseline's click-block
///   frame is silent and cannot alias; any change in [block start, click) is the click's
///   own time-domain aliasing from non-flat per-bin gains (the smoothed covariance still
///   holds the background). The M2-prep metric (silent only until the click) also counted
///   the background AFTER the click, re-rendered with the click block's gains and aliased
///   backward: measured -41.1/-42.3/-40.9 dB at B=64/128/256 with the onset rule (where
///   the click itself is -131 dB), -27.0/-37.6/-38.4 dB without.
/// * report only: the same clean leakage for a click only ~3-6 dB above the background's
///   smoothed power (0.2 peak), where the onset rule is partial or off (D-030).
#[test]
fn click_over_ambience_pre_echo() {
    for &b in &[64usize, 128, 256] {
        let n = b * (48000 / b);
        // [re-steer, clean leakage @ 0.5, clean leakage @ 0.2 (report)]
        let mut worst = [f64::NEG_INFINITY; 3];
        for (mode, (clean, amp)) in [(false, 0.5f32), (true, 0.5), (true, 0.2)]
            .into_iter()
            .enumerate()
        {
            for k in 0..4 {
                // Clean metric: click >= 7 samples into its block (a pre-click window).
                let t = if clean {
                    24000 + 7 + (k * 53) % (b - 8)
                } else {
                    24000 + (k * 53) % b
                };
                let blk = t / b * b;
                let mut bl = noise(n, 101, 0.0158);
                let mut br = noise(n, 202, 0.0158);
                if clean {
                    let g0 = blk - 2 * b - 600;
                    bl[g0..blk + b].fill(0.0);
                    br[g0..blk + b].fill(0.0);
                }
                let (bl_o, br_o) = run(&mut upmixer(b), &[bl.clone(), br.clone()]);
                let phi: f64 = [0.0, FRAC_PI_4, FRAC_PI_2, 0.4][k];
                let (mut cl, mut cr) = (bl, br);
                cl[t] += amp * phi.cos() as f32;
                cr[t] += amp * phi.sin() as f32;
                let (cl_o, cr_o) = run(&mut upmixer(b), &[cl, cr]);
                for (y, base) in [(&cl_o, &bl_o), (&cr_o, &br_o)] {
                    let d: Vec<f32> = y.iter().zip(base.iter()).map(|(a, c)| a - c).collect();
                    assert_eq!(
                        energy(&d[..blk]),
                        0.0,
                        "B={b}: output changed before click block"
                    );
                    let pre = energy(&d[blk..t]);
                    let post = energy(&d[t..t + 600]);
                    worst[mode] = worst[mode].max(10.0 * (pre.max(1e-300) / post).log10());
                }
            }
        }
        println!(
            "B={b}: in-block before click: re-steer {:.1} dB, clean click leakage {:.1} dB (re click response); report: 0.2-peak click {:.1} dB",
            worst[0], worst[1], worst[2]
        );
        // Re-steer is bounded by background(-30 dB)-to-click energy over <= B samples.
        assert!(worst[0] < -5.0, "B={b}: re-steer {:.1} dB", worst[0]);
        // D-031: clean metric, onset rule fully engaged (flat gains in the click block):
        // measured -130.9/-133.6/-131.5 dB at B=64/128/256 (without the rule -27.1/-44.6/
        // -47.1). Gate -100 dB: far below audibility, 30 dB above the measured f32 floor
        // so FFT/rounding changes do not trip it, and any partial engagement (t < 1:
        // -40 dB and worse) fails it.
        assert!(worst[1] < -100.0, "B={b}: click leakage {:.1} dB", worst[1]);
    }
}

/// Two simultaneous band-disjoint broadband sources: low band (<~1.5 kHz) hard left,
/// high band (>~4 kHz) hard right, continuous. Returns (L, R) inputs.
fn two_sources(n: usize) -> (Vec<f32>, Vec<f32>) {
    let lo = noise(n, 1, 0.3);
    let hi = noise(n, 2, 0.3);
    let mut lp = vec![0.0f32; n];
    let mut acc = 0.0f32;
    for i in 0..n {
        acc += lo[i] - if i >= 16 { lo[i - 16] } else { 0.0 };
        lp[i] = acc / 16.0 * 3.0;
    }
    let hp: Vec<f32> = (0..n)
        .map(|i| hi[i] - if i > 0 { hi[i - 1] } else { 0.0 })
        .collect();
    (lp, hp)
}

/// Per-block upmix trace: (onset blend, low-band az, high-band az, max band spread).
type Trace = Vec<(f32, f64, f64, f64)>;

fn run_traced(up: &mut Renderer, l: &[f32], r: &[f32]) -> (Vec<f32>, Vec<f32>, Trace) {
    let b = up.block();
    let n = l.len();
    let (mut ol, mut or) = (vec![0.0f32; n], vec![0.0f32; n]);
    let mut tr = Vec::with_capacity(n / b);
    for k in 0..n / b {
        let (lo, hi) = (k * b, (k + 1) * b);
        up.process(&[&l[lo..hi], &r[lo..hi]], &mut ol[lo..hi], &mut or[lo..hi]);
        let u = up.upmixer().unwrap();
        let az: Vec<f64> = (0..u.bands()).map(|bi| u.band_azimuth(bi)).collect();
        let spread = az.iter().fold(0.0f64, |m, a| m.max((a - az[0]).abs()));
        tr.push((u.onset_blend(), az[1], az[az.len() - 2], spread));
    }
    (ol, or, tr)
}

/// Onset rule (round 3): (a) in steady state two simultaneous distinct-direction sources
/// never trigger it and stay separated in every block; (b) a loud centre click on top of
/// them makes its block's estimates broadband (all bands one direction, flat gains), for
/// the click block and the next one (whose 2B frame still holds the click); (c) the
/// separation comes back afterwards no later than without the rule (the recovery is the
/// smoothed covariance's transient capture, unchanged). Prints what happens in the onset
/// blocks and the output change the rule causes there (vs `onset_db = 0`).
#[test]
fn onset_rule_steady_separation_and_onset_block() {
    for (&b, scale) in [64usize, 128, 256]
        .iter()
        .flat_map(|b| [(b, 0.1f32), (b, 0.01)])
    {
        let n = b * (96000 / b);
        // Sources at about -30..-36 dBFS rms (2B-frame power ~0.1); centre click 1.0 peak
        // per channel: ~+13 dB over the sources' frame power.
        let (l, r) = two_sources(n);
        let (mut cl, mut cr): (Vec<f32>, Vec<f32>) = (
            l.iter().map(|v| v * scale).collect(),
            r.iter().map(|v| v * scale).collect(),
        );
        println!("B={b}: sources x{scale}");
        let t_click = n / 2 + 21;
        let kc = t_click / b;
        cl[t_click] += 1.0;
        cr[t_click] += 1.0;
        let mut off_cfg = bank_nosplit(Layout::Stereo, true, b);
        off_cfg.lf_crossover_hz = 250.0;
        off_cfg.upmix_params.onset_db = 0.0;
        let mut res = vec![];
        for mut up in [
            upmixer_default(b),
            Renderer::new(kemar(), FS, off_cfg).unwrap(),
        ] {
            res.push(run_traced(&mut up, &cl, &cr));
        }
        let (ref yl, ref yr, ref tr) = res[0];
        let fired_steady = tr[32..kc].iter().filter(|x| x.0 > 0.0).count();
        let worst = tr[32..kc].iter().fold((0.0f64, 0.0f64), |m, x| {
            (m.0.max((x.1 - 90.0).abs()), m.1.max((x.2 + 90.0).abs()))
        });
        println!(
            "B={b}: steady: onset fired in {fired_steady} of {} blocks, worst |az err| low {:.1} high {:.1} deg",
            kc - 32,
            worst.0,
            worst.1
        );
        for i in 0..4 {
            let (t, alo, ahi, sp) = tr[kc + i];
            let o = res[1].2[kc + i];
            println!(
                "B={b}: click block +{i}: onset blend {t:.2}, low band {alo:+.0} high band {ahi:+.0} deg, band spread {sp:.1} deg (rule off: low {:+.0} high {:+.0}, spread {:.1})",
                o.1, o.2, o.3
            );
        }
        // Blocks until both sources are back within 15 degrees (steady-state accuracy).
        let back = |tr: &Trace| {
            tr[kc..]
                .iter()
                .position(|(t, alo, ahi, _)| {
                    *t == 0.0 && (alo - 90.0).abs() < 15.0 && (ahi + 90.0).abs() < 15.0
                })
                .unwrap_or(usize::MAX)
        };
        let (b_on, b_off) = (back(tr), back(&res[1].2));
        // Output change caused by the rule: the onset blocks' re-rendering (both ears),
        // re the whole output over the click's response.
        let w = kc * b..(kc * b + 2 * b + 6000).min(n);
        let diff: f64 = [(yl, &res[1].0), (yr, &res[1].1)]
            .iter()
            .map(|(a, c)| {
                let d: Vec<f32> = a[w.clone()]
                    .iter()
                    .zip(&c[w.clone()])
                    .map(|(x, y)| x - y)
                    .collect();
                energy(&d)
            })
            .sum();
        let tot = energy(&yl[w.clone()]) + energy(&yr[w.clone()]);
        println!(
            "B={b}: separation back within 15 deg after {b_on} blocks ({:.1} ms), rule off {b_off} blocks; output change by the rule {:.1} dB re output over the click response",
            b_on as f64 * b as f64 / FS * 1e3,
            10.0 * (diff.max(1e-300) / tot).log10()
        );
        // Click placement: click contribution (with-click minus no-click render, same
        // rule) vs the ideal centre rendering sqrt2 * HRIR(0 deg) (L = R = 1 is s = sqrt2
        // at the centre), first 256 samples (the background re-steer dominates later).
        let set = &kemar().set;
        let m0 = set.nearest(0.0, 0.0);
        let mut place = vec![];
        let bg: (Vec<f32>, Vec<f32>) = (
            l.iter().map(|v| v * scale).collect(),
            r.iter().map(|v| v * scale).collect(),
        );
        for (i, cfg) in [bank_cfg(Layout::Stereo, true, b), off_cfg]
            .into_iter()
            .enumerate()
        {
            let mut up = Renderer::new(kemar(), FS, cfg).unwrap();
            let g0 = grid_gain(&up, m0);
            let (bl, br, _) = run_traced(&mut up, &bg.0, &bg.1);
            let mut e = (0.0, 0.0);
            for (ear, (y, base)) in [(&res[i].0, &bl), (&res[i].1, &br)].into_iter().enumerate() {
                let h = composite(m0, ear, g0);
                for (j, hv) in h.iter().enumerate().take(256) {
                    let d = (y[t_click + j] - base[t_click + j]) as f64;
                    let want = std::f64::consts::SQRT_2 * hv;
                    e.0 += (d - want).powi(2);
                    e.1 += want * want;
                }
            }
            place.push(10.0 * (e.0 / e.1).log10());
        }
        println!(
            "B={b}: centre-click rendering error re ideal 0 deg (first 256 samples): rule on {:.1} dB, rule off {:.1} dB",
            place[0], place[1]
        );
        assert_eq!(fired_steady, 0, "B={b}: onset rule fired in steady state");
        // D-240: the estimator gate (15 deg) is on the pan POSITION, as before the pan image
        // law (90 deg x pan position = the pre-D-240 azimuth; same numbers as then: 10.7 / 8.4 /
        // 5.5 low, 3.7 / 3.7 / 3.3 high). The rendered azimuth error of these hard-panned
        // sources is larger near ±90 (law slope 2 there; measured 19.6 / 15.7 / 10.5 low, 7.1 /
        // 7.1 / 6.5 high, i.e. lateral position sin(az) >= 0.94): gated at 22 deg.
        let pc = hrtf_core::UpmixParams::default().pan_center;
        let pos = |e: f64| 90.0 - 90.0 * hrtf_core::spatial::pan_image_inv((90.0 - e) / 90.0, pc);
        println!(
            "B={b}: steady worst pan-position error low {:.1} high {:.1} deg",
            pos(worst.0),
            pos(worst.1)
        );
        assert!(
            pos(worst.0) < 15.0 && pos(worst.1) < 15.0,
            "B={b}: {worst:?}"
        );
        assert!(worst.0 < 22.0 && worst.1 < 22.0, "B={b}: {worst:?}");
        assert_eq!(tr[kc].0, 1.0, "B={b}: click block not broadband");
        assert!(
            tr[kc].3 < 1e-6,
            "B={b}: click block bands differ by {} deg",
            tr[kc].3
        );
        assert!(
            b_on <= b_off + 1,
            "B={b}: recovery {b_on} vs {b_off} blocks"
        );
        if scale <= 0.01 {
            // Dominant click (+33 dB): the rule must not misplace it (measured on/off
            // -10.6/-10.4 dB at B=64). With loud simultaneous sources (+13 dB, report
            // only) the onset block's broadband direction is the power-weighted mix: both
            // variants misplace the click in its first block (smoothing), the rule by
            // 0.5-2.5 dB more waveform error (DECISIONS D-030).
            assert!(place[0] <= place[1] + 0.5, "B={b}: placement {place:?}");
        }
    }
}

// ---- D-140: this file is a generated copy of `upmix.rs` run with `upmix_synth = bank`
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
