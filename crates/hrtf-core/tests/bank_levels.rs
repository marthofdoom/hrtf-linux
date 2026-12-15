//! D-140 COPY: `levels.rs` with every RenderConfig built by `bank_cfg` / `bank_nosplit`
//! (`upmix_synth = bank`); same gates as the original. Do not edit by hand: regenerate.
#![allow(unused_imports)]
//! Level neutrality (D-016/D-018): per-ear level vs plain playback per layout and signal,
//! sample-rate independence, upmix total power vs direct-to-ambience ratio, anti-phase /
//! LF behaviour of the stereo LF split, and "smoothing is not a ducker".
//! Every assertion prints the numbers it checks.
mod common;
use common::*;
use hrtf_core::levels::*;
use hrtf_core::{default_hrir_path, prepare, Layout, RenderConfig, Renderer};
use std::f64::consts::FRAC_PI_4;

const ALL: [(&str, Layout, bool); 5] = [
    ("mono", Layout::Mono, false),
    ("stereo off", Layout::Stereo, false),
    ("stereo on", Layout::Stereo, true),
    ("5.1", Layout::Surround51, false),
    ("7.1", Layout::Surround71, false),
];

/// Calibration reference (decorrelated pink) hits the target; other signals stay within
/// documented bounds. Those bounds are the HRTF's own direction-dependent spectrum (e.g.
/// the frontal 8 kHz notch), not level errors: measured values + 0.5 dB regression margin.
#[test]
fn per_layout_levels_vs_plain_playback() {
    let h = kemar();
    // (signal, bound dB) for fixed layouts; upmix uses the second number.
    let bounds: [(&str, f64, f64); 8] = [
        ("white", 2.3, 2.5),
        ("pink", 0.1, 0.5),
        ("oct 125 Hz", 1.5, 1.5),
        ("oct 1 kHz", 2.5, 2.5),
        ("oct 4 kHz", 2.0, 4.0),
        ("oct 8 kHz", 6.5, 3.5),
        ("tone 1 kHz", 3.5, 3.5),
        ("tone 60 Hz", 0.5, 0.5),
    ];
    let mut fails = vec![];
    for (name, layout, upmix) in ALL {
        for (sig, shape) in standard_shapes() {
            let d = level_of(h, layout, upmix, Coherence::Decorrelated, shape, 128).unwrap();
            let (_, bf, bu) = bounds.iter().find(|b| b.0 == sig).copied().unwrap();
            let bound = if upmix { bu } else { bf };
            println!(
                "{name:10} {sig:11}: L {:+.2} R {:+.2} dB (bound ±{bound})",
                d[0], d[1]
            );
            if d.iter().any(|v| v.abs() > bound) {
                fails.push(format!(
                    "{name} {sig}: {:+.2}/{:+.2} > ±{bound}",
                    d[0], d[1]
                ));
            }
        }
    }
    assert!(fails.is_empty(), "level bounds exceeded: {fails:#?}");
}

/// H3: calibration does not depend on the graph rate (fixed layouts within 0.1 dB;
/// the upmix's estimator works on rate-dependent bins: reported, bound 0.5 dB).
#[test]
fn level_is_sample_rate_independent() {
    let rates = [44100.0, 48000.0, 96000.0];
    let hs: Vec<_> = rates
        .iter()
        .map(|&r| prepare(&default_hrir_path(), r).unwrap())
        .collect();
    for (name, layout, upmix) in ALL {
        for (sig, shape) in [("pink", Shape::pink()), ("white", Shape::white())] {
            let v: Vec<[f64; 2]> = hs
                .iter()
                .map(|h| level_of(h, layout, upmix, Coherence::Decorrelated, shape, 128).unwrap())
                .collect();
            let spread = (0..2)
                .map(|e| {
                    let (mn, mx) = v
                        .iter()
                        .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x[e]), b.max(x[e])));
                    mx - mn
                })
                .fold(0.0, f64::max);
            let bound = if upmix { 0.5 } else { 0.1 };
            println!(
                "{name:10} {sig}: 44.1k {:+.3} 48k {:+.3} 96k {:+.3} (L) spread {spread:.3} dB",
                v[0][0], v[1][0], v[2][0]
            );
            assert!(
                spread <= bound,
                "{name} {sig}: rate spread {spread:.3} dB > {bound}"
            );
        }
    }
}

/// H2: upmix total two-ear power out/in within ±0.5 dB for DAR -100..+100 dB, three pans,
/// all block sizes; and upmix on vs off within 0.5 dB on decorrelated pink.
#[test]
fn upmix_total_power_vs_dar() {
    let h = kemar();
    let n = period_for(FS);
    let s = periodic_comb(Shape::pink(), n, FS, 7, NOISE_RMS, (3, 0));
    let al = periodic_comb(Shape::pink(), n, FS, 8, NOISE_RMS, (3, 1));
    let ar = periodic_comb(Shape::pink(), n, FS, 9, NOISE_RMS, (3, 2));
    let mut worst = (0.0f64, String::new());
    for &b in &[64usize, 128, 256] {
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
                let (o, rf) = powers(h, bank_cfg(Layout::Stereo, true, b), &[l, r]).unwrap();
                let t = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
                if t.abs() > worst.0.abs() {
                    worst = (t, format!("B={b} phi={phi:.2} DAR {dar:+}"));
                }
                assert!(
                    t.abs() <= 0.5,
                    "B={b} phi={phi:.2} DAR {dar:+} dB: total {t:+.2} dB"
                );
            }
        }
    }
    println!("DAR sweep worst {:+.2} dB at {}", worst.0, worst.1);
    let on = level_of(
        h,
        Layout::Stereo,
        true,
        Coherence::Decorrelated,
        Shape::pink(),
        128,
    )
    .unwrap();
    let off = level_of(
        h,
        Layout::Stereo,
        false,
        Coherence::Decorrelated,
        Shape::pink(),
        128,
    )
    .unwrap();
    println!("pink: upmix on {on:+.2?} off {off:+.2?}");
    for e in 0..2 {
        assert!((on[e] - off[e]).abs() <= 0.5, "on {on:?} vs off {off:?}");
    }
}

/// M1: anti-phase / wide LF content is not cancelled (stereo, upmix on and off), and the
/// LF split has no notch: narrow (1/6-oct) pink bands 50 Hz..2 fc (500 Hz) for in-phase
/// and uncorrelated input stay within -1/+3.5 dB (up to +3 dB is coherent summation of a
/// centre signal through two virtual speakers above the split, physics). Up to 1 kHz is
/// printed; above ~600 Hz the ±30° pair's phantom-centre comb begins (-1.4 dB at 800 Hz
/// in-phase), which is HRTF/speaker physics, not the split.
#[test]
fn antiphase_lf_and_split_has_no_notch() {
    let h = kemar();
    for upmix in [false, true] {
        for (sig, shape) in [
            ("oct 125 Hz", Shape::octave(125.0)),
            ("tone 60 Hz", Shape::Tone { f: 60.0 }),
        ] {
            let d = level_of(h, Layout::Stereo, upmix, Coherence::AntiPhase, shape, 128).unwrap();
            println!("anti-phase upmix={upmix} {sig}: {:+.2} dB", d[0]);
            assert!(
                d[0].abs() <= 1.0 && d[1].abs() <= 1.0,
                "anti-phase {sig} upmix={upmix}: {d:?}"
            );
        }
        let mut f = 50.0f64;
        while f <= 1000.0 {
            let band = Shape::Pink {
                lo: f * 2f64.powf(-1.0 / 12.0),
                hi: f * 2f64.powf(1.0 / 12.0),
            };
            let mut row = format!("upmix={upmix} {f:6.0} Hz:");
            for coh in [
                Coherence::InPhase,
                Coherence::Decorrelated,
                Coherence::AntiPhase,
            ] {
                let d = level_of(h, Layout::Stereo, upmix, coh, band, 128).unwrap();
                row += &format!(" {coh:?} {:+.2}", d[0]);
                if coh != Coherence::AntiPhase && f <= 500.0 {
                    assert!(d[0] > -1.0 && d[0] < 3.5, "{row}: {coh:?} {d:?}");
                }
            }
            println!("{row}");
            f *= 2f64.powf(1.0 / 3.0);
        }
    }
}

/// The power-weighted smoother must not duck: background level after a loud click (once
/// the click's own response has ended) equals the background-only render within 0.5 dB.
#[test]
fn smoothing_is_not_a_ducker() {
    let h = kemar();
    let b = 128;
    let n = b * 400;
    let bl = noise(n, 101, 0.05);
    let br = noise(n, 202, 0.05);
    let mut cl = bl.clone();
    let mut cr = br.clone();
    let t = 20000;
    cl[t] += 0.9;
    cr[t] += 0.9 * 0.3;
    let mk = || Renderer::new(h, FS, bank_cfg(Layout::Stereo, true, b)).unwrap();
    let (a0, a1) = run(&mut mk(), &[bl, br]);
    let (c0, c1) = run(&mut mk(), &[cl, cr]);
    let resp = h.set.ir_len() + h.eq_fir.len();
    for (lo_ms, hi_ms) in [(0.0, 20.0), (20.0, 60.0), (60.0, 200.0)] {
        let lo = t + resp + (lo_ms * 48.0) as usize;
        let hi = t + resp + (hi_ms * 48.0) as usize;
        let p = |x: &[f32]| energy(&x[lo..hi]);
        let d = 10.0 * ((p(&c0) + p(&c1)) / (p(&a0) + p(&a1))).log10();
        println!("after click +{lo_ms}..{hi_ms} ms (after its response): background {d:+.2} dB");
        assert!(d.abs() < 0.5, "background changed by {d:+.2} dB");
    }
}

/// D-033: every directional speaker of 5.1/7.1 alone (pink, unit feed) renders the same
/// TOTAL two-ear power (a hard-panned source has unequal ears, so compare the ear sum),
/// equal to the layout's per-speaker target T/N; per channel the level vs its own
/// plain-playback (BS.775 downmix) changes by the documented trade-off (fronts/centre
/// down, surrounds up). Decorrelated pink over all channels stays at the downmix total
/// (checked in `per_layout_levels_vs_plain_playback`).
#[test]
fn surround_speakers_equal_level() {
    let h = kemar();
    let n = period_for(FS);
    for layout in [Layout::Surround51, Layout::Surround71] {
        let names: Vec<&str> = layout
            .speakers()
            .iter()
            .map(|s| match s {
                hrtf_core::layout::Speaker::At { name, .. } => *name,
                hrtf_core::layout::Speaker::Lfe => "LFE",
            })
            .collect();
        let targets = layout.calibration_targets();
        let x = periodic(Shape::pink(), n, FS, 4242, NOISE_RMS);
        let p_in = power(&x);
        let (mut mn, mut mx) = (f64::MAX, f64::MIN);
        let lfe = layout.lfe_index();
        for ch in 0..layout.channels() {
            if Some(ch) == lfe {
                continue;
            }
            let ins: Vec<Vec<f32>> = (0..layout.channels())
                .map(|c| if c == ch { x.clone() } else { vec![0.0; n] })
                .collect();
            let (o, rf) = powers(h, bank_cfg(layout, false, 128), &ins).unwrap();
            let tot = 10.0 * ((o[0] + o[1]) / p_in).log10();
            let t = targets[ch][0].powi(2) + targets[ch][1].powi(2);
            let vs_target = tot - 10.0 * t.log10();
            let vs_plain = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
            println!(
                "{} {:3}: ear sum {tot:+.2} dB re feed (target {:+.2}, err {vs_target:+.3}), L {:+.2} R {:+.2} dB re feed, vs own plain playback {vs_plain:+.2} dB",
                layout.name(),
                names[ch],
                10.0 * t.log10(),
                10.0 * (o[0] / p_in).log10(),
                10.0 * (o[1] / p_in).log10(),
            );
            mn = mn.min(tot);
            mx = mx.max(tot);
            assert!(
                vs_target.abs() < 0.05,
                "{} ch{ch}: {vs_target:+.3} dB",
                layout.name()
            );
        }
        println!(
            "{}: single-speaker ear-sum spread {:.3} dB",
            layout.name(),
            mx - mn
        );
        assert!(mx - mn < 0.1, "{}: spread {:.3} dB", layout.name(), mx - mn);
    }
}

/// The upmix level is checked at every block size the node runs (B <= 256): decorrelated
/// pink within the 0.5 dB upmix bound at B=64/128/256. At B=64 L and R differ (measured
/// +0.13/+0.30 dB for the standard seeds): realisation-dependent estimator noise (spurious
/// direct fraction for decorrelated input; the mean bias shrinks with longer smoothing,
/// +0.22/+0.11/+0.05 dB at 20/40/80 ms, tests/upmix_sweep.rs `round3_pink_lr_asymmetry`),
/// NOT a handedness defect: swapping the input channels mirrors the result exactly.
#[test]
fn upmix_pink_level_all_blocks_and_mirror_symmetry() {
    let h = kemar();
    let n = period_for(FS);
    let ins = make_inputs(
        Layout::Stereo,
        Shape::pink(),
        Coherence::Decorrelated,
        n,
        FS,
    );
    let swapped = vec![ins[1].clone(), ins[0].clone()];
    for &b in &[64usize, 128, 256] {
        let cfg = bank_cfg(Layout::Stereo, true, b);
        let d = level_db(h, cfg, &ins).unwrap();
        let s = level_db(h, cfg, &swapped).unwrap();
        println!(
            "upmix pink B={b}: L {:+.3} R {:+.3} dB; channels swapped: L {:+.3} R {:+.3} dB",
            d[0], d[1], s[0], s[1]
        );
        assert!(d.iter().all(|v| v.abs() <= 0.5), "B={b}: {d:?}");
        assert!(
            (d[0] - s[1]).abs() < 0.01 && (d[1] - s[0]).abs() < 0.01,
            "B={b}: not mirror-symmetric {d:?} vs {s:?}"
        );
    }
}

/// Local `level_of` using the BANK synthesis (shadows the glob-imported default-config one).
fn level_of(
    hrtf: &hrtf_core::Hrtf,
    layout: Layout,
    upmix: bool,
    coh: Coherence,
    shape: Shape,
    block: usize,
) -> Result<[f64; 2], String> {
    let fs = hrtf.sample_rate();
    let n = period_for(fs);
    let inputs = make_inputs(layout, shape, coh, n, fs);
    let cfg = bank_cfg(layout, upmix, block);
    let lti = !(layout == Layout::Stereo && upmix);
    if lti && coh == Coherence::Decorrelated && inputs.len() > 1 {
        level_db_power_sum(hrtf, cfg, &inputs)
    } else {
        level_db(hrtf, cfg, &inputs)
    }
}

// ---- D-140: this file is a generated copy of `levels.rs` run with `upmix_synth = bank`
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
