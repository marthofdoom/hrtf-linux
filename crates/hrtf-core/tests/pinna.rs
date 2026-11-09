//! `pinna_strength` (D-130..D-133): s = 1 is bit-identical to the tree before the option
//! (gate 1); ITD/onset/broadband ILD are preserved for s < 1 (gate 2); the frontal
//! 6-10 kHz notch and 13-14 kHz hump shrink monotonically with s (gate 3); level
//! neutrality (D-016) holds for s = 0.5 and 0 (gate 4). Every check prints its numbers.
mod common;
use common::*;
use hrtf_core::levels::*;
use hrtf_core::pinna::scale_pinna;
use hrtf_core::{default_hrir_path, prepare_with, HrirSet, Hrtf, Layout, PinnaParams};
use hrtf_core::{RenderConfig, Renderer, UpmixMode};
use std::sync::OnceLock;

fn pp(s: f64) -> PinnaParams {
    PinnaParams {
        strength: s,
        ..PinnaParams::default()
    }
}

fn prepared(s: f64) -> Hrtf {
    prepare_with(&default_hrir_path(), FS, &pp(s)).unwrap()
}

fn half() -> &'static Hrtf {
    static H: OnceLock<Hrtf> = OnceLock::new();
    H.get_or_init(|| prepared(0.5))
}
fn zero() -> &'static Hrtf {
    static H: OnceLock<Hrtf> = OnceLock::new();
    H.get_or_init(|| prepared(0.0))
}

fn fnv(acc: u64, x: &[f32]) -> u64 {
    x.iter().fold(acc, |h, v| {
        v.to_bits()
            .to_le_bytes()
            .iter()
            .fold(h, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
    })
}

fn fingerprint(h: &Hrtf, cfg: RenderConfig) -> u64 {
    let n = 32 * 256;
    let inputs: Vec<Vec<f32>> = (0..cfg.layout.channels())
        .map(|c| {
            let mut x = noise(n, 70 + c as u64, 0.3);
            x[3000 + 100 * c] = 0.9;
            x
        })
        .collect();
    let mut r = Renderer::new(h, FS, cfg).unwrap();
    let (ol, or) = run(&mut r, &inputs);
    fnv(fnv(0xcbf2_9ce4_8422_2325, &ol), &or)
}

fn cases() -> Vec<(&'static str, RenderConfig)> {
    let mut v = Vec::new();
    for (name, mode) in [("auto", UpmixMode::Auto), ("relocate", UpmixMode::Relocate)] {
        let mut c = RenderConfig::new(Layout::Stereo, true, 128);
        c.upmix_params.mode = mode;
        v.push((name, c));
    }
    v.push(("5.1", RenderConfig::new(Layout::Surround51, false, 128)));
    v.push(("7.1", RenderConfig::new(Layout::Surround71, false, 128)));
    v
}

/// Gate 1: explicit s = 1 skips the transform: the prepared set, EQ and output are
/// bit-identical to `prepare` (the pre-option path; its golden fingerprints are in
/// tests/room.rs and tests/upmix_v2.rs, unchanged). s < 1 does change the output.
#[test]
fn strength_one_is_bit_identical() {
    let a = kemar();
    let b = prepared(1.0);
    assert!(!b.report.pinna.applied);
    assert_eq!(a.set.ir_len(), b.set.ir_len());
    for m in 0..a.set.len() {
        for e in 0..2 {
            assert!(a.set.ir(m, e) == b.set.ir(m, e), "IR m {m} ear {e}");
        }
    }
    assert!(a.eq_fir == b.eq_fir);
    for (name, cfg) in cases() {
        let (fa, fb, fh) = (
            fingerprint(a, cfg),
            fingerprint(&b, cfg),
            fingerprint(half(), cfg),
        );
        println!("{name:9}: default {fa:#018x} s=1 {fb:#018x} s=0.5 {fh:#018x}");
        assert_eq!(fa, fb, "{name}");
        assert_ne!(fa, fh, "{name}: s=0.5 must change the output");
    }
}

/// Cross-correlation lag of R vs L in samples (parabolic interpolation), |lag| <= 60;
/// `lp_hz` > 0 low-passes both first (brick wall, FFT): the LF ITD the ear uses.
fn xcorr_lag(l: &[f64], r: &[f64], lp_hz: f64, fs: f64) -> f64 {
    let lp = |x: &[f64]| -> Vec<f64> {
        if lp_hz <= 0.0 {
            return x.to_vec();
        }
        let nf = 8192;
        let mut planner = realfft::RealFftPlanner::<f64>::new();
        let (f, i) = (planner.plan_fft_forward(nf), planner.plan_fft_inverse(nf));
        let mut t = f.make_input_vec();
        t[..x.len()].copy_from_slice(x);
        let mut c = f.make_output_vec();
        f.process(&mut t, &mut c).unwrap();
        for (k, v) in c.iter_mut().enumerate() {
            if k as f64 * fs / nf as f64 > lp_hz {
                *v = num_complex::Complex::new(0.0, 0.0);
            }
        }
        i.process(&mut c, &mut t).unwrap();
        t[..2048].iter().map(|v| v / nf as f64).collect()
    };
    let (l, r) = (lp(l), lp(r));
    let cc = |lag: i64| -> f64 {
        let mut s = 0.0;
        for (i, &x) in l.iter().enumerate() {
            let j = i as i64 + lag;
            if j >= 0 && (j as usize) < r.len() {
                s += x * r[j as usize];
            }
        }
        s
    };
    let mut best = (0i64, f64::NEG_INFINITY);
    for lag in -60i64..=60 {
        let s = cc(lag);
        if s > best.1 {
            best = (lag, s);
        }
    }
    let (y0, y1, y2) = (cc(best.0 - 1), best.1, cc(best.0 + 1));
    let den = y0 - 2.0 * y1 + y2;
    best.0 as f64
        + if den != 0.0 {
            0.5 * (y0 - y2) / den
        } else {
            0.0
        }
}

fn e(x: &[f64]) -> f64 {
    x.iter().map(|v| v * v).sum()
}

/// Gate 2: ITD (LF cross-correlation change < 15 us: KEMAR worst 12.2 us at az 135, s = 0,
/// outward, ~3 % of that ITD; the lateral ITD JND is several times larger; D-132; broadband xcorr < 1 sample) and onset (exact)
/// unchanged, broadband ILD within 1 dB (energy is preserved per IR: ~0), on the native set for
/// s in {0.75, 0.5, 0.25, 0} at directions around the head and in elevation.
#[test]
fn itd_onset_ild_preserved() {
    let raw = HrirSet::load(&default_hrir_path()).unwrap();
    let dirs = [
        (0.0, 0.0),
        (30.0, 0.0),
        (60.0, 0.0),
        (90.0, 0.0),
        (135.0, 0.0),
        (180.0, 0.0),
        (-45.0, 0.0),
        (-110.0, 0.0),
        (0.0, 40.0),
        (60.0, -30.0),
        (-150.0, 20.0),
        (0.0, 90.0),
    ];
    let (mut worst_ild, mut worst_lf, mut worst_bb) = (0.0f64, 0.0f64, 0.0f64);
    for s in [0.75, 0.5, 0.25, 0.0] {
        let t0 = std::time::Instant::now();
        let (set, rep) = scale_pinna(&raw, &pp(s)).unwrap();
        println!(
            "s={s}: len {} -> {}, tail cut {:.1} dB, {:.0} ms ({:.0} ms incl. clone)",
            rep.from_len,
            rep.to_len,
            rep.worst_tail_db,
            rep.ms,
            t0.elapsed().as_secs_f64() * 1e3
        );
        assert!(rep.worst_tail_db <= -100.0);
        for &(az, el) in &dirs {
            let m = raw.nearest(az, el);
            let (l0, r0) = (raw.ir(m, 0), raw.ir(m, 1));
            let (l1, r1) = (set.ir(m, 0), set.ir(m, 1));
            let fs = raw.sample_rate();
            let us = 1e6 / fs;
            let (lf0, lf1) = (xcorr_lag(l0, r0, 1500.0, fs), xcorr_lag(l1, r1, 1500.0, fs));
            let (bb0, bb1) = (xcorr_lag(l0, r0, 0.0, fs), xcorr_lag(l1, r1, 0.0, fs));
            let on0 = [onset(l0, 0.1), onset(r0, 0.1)];
            let on1 = [onset(l1, 0.1), onset(r1, 0.1)];
            let ild0 = 10.0 * (e(l0) / e(r0)).log10();
            let ild1 = 10.0 * (e(l1) / e(r1)).log10();
            worst_ild = worst_ild.max((ild1 - ild0).abs());
            worst_lf = worst_lf.max((lf1 - lf0).abs() * us);
            worst_bb = worst_bb.max((bb1 - bb0).abs() * us);
            println!(
                "  az {az:+5} el {el:+3}: ITD(<1.5k) {:+.1} -> {:+.1} us, xcorr broadband {:+.2} -> {:+.2} smp, onset {on0:?} -> {on1:?}, ILD {ild0:+.2} -> {ild1:+.2} dB",
                lf0 * us, lf1 * us, bb0, bb1
            );
            assert!(
                (lf1 - lf0).abs() * us < 15.0,
                "s={s} az {az} el {el}: LF ITD"
            );
            assert!(
                (bb1 - bb0).abs() < 1.0,
                "s={s} az {az} el {el}: broadband lag"
            );
            assert_eq!(on0, on1, "s={s} az {az} el {el}: onset");
            assert!(
                (ild1 - ild0).abs() < 1.0,
                "s={s} az {az} el {el}: broadband ILD change {:.2} dB",
                ild1 - ild0
            );
        }
    }
    println!(
        "worst: broadband ILD change {worst_ild:.3} dB, LF ITD {worst_lf:.2} us, broadband xcorr {worst_bb:.2} us"
    );
}

/// 1/6-octave band level (dB) of `x` around `fc`, from a zero-padded FFT.
fn band_db(x: &[f64], fs: f64, fc: f64) -> f64 {
    let nf = 1 << 16;
    let mut planner = realfft::RealFftPlanner::<f64>::new();
    let f = planner.plan_fft_forward(nf);
    let mut t = f.make_input_vec();
    t[..x.len().min(nf)].copy_from_slice(&x[..x.len().min(nf)]);
    let mut c = f.make_output_vec();
    f.process(&mut t, &mut c).unwrap();
    let (lo, hi) = (fc / 2f64.powf(1.0 / 12.0), fc * 2f64.powf(1.0 / 12.0));
    let (mut s, mut k) = (0.0, 0);
    for (i, v) in c.iter().enumerate() {
        let fr = i as f64 * fs / nf as f64;
        if fr >= lo && fr < hi {
            s += v.norm_sqr();
            k += 1;
        }
    }
    10.0 * (s / k as f64).log10()
}

/// (notch, hump) of the equalised frontal IR (HRIR * DF EQ, what the renderer applies):
/// min over 6.3/7.1/8/9 kHz and max over 12.7/14.3 kHz, dB re the 0.5-2 kHz median.
fn notch_hump(h: &Hrtf, az: f64, ear: usize) -> (f64, f64) {
    let m = h.set.nearest(az, 0.0);
    let x = h.composite_ir(m, ear);
    let fs = h.sample_rate();
    let mut refs: Vec<f64> = (0..13)
        .map(|k| band_db(&x, fs, 500.0 * 2f64.powf(k as f64 / 6.0)))
        .collect();
    refs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let r = refs[6];
    let notch = [6300.0, 7100.0, 8000.0, 9000.0]
        .iter()
        .map(|&f| band_db(&x, fs, f) - r)
        .fold(f64::MAX, f64::min);
    let hump = [12700.0, 14300.0]
        .iter()
        .map(|&f| band_db(&x, fs, f) - r)
        .fold(f64::MIN, f64::max);
    (notch, hump)
}

/// Gate 3: the frontal notch (6-10 kHz) and the 13-14 kHz hump shrink monotonically
/// with s; s = 0.3 at least halves the notch depth.
#[test]
fn frontal_notch_shrinks_with_strength() {
    let ss = [1.0, 0.6, 0.3, 0.0];
    let hs: Vec<Hrtf> = ss.iter().map(|&s| prepared(s)).collect();
    for ear in 0..2 {
        let v: Vec<(f64, f64)> = hs.iter().map(|h| notch_hump(h, 0.0, ear)).collect();
        for (s, (n, hm)) in ss.iter().zip(&v) {
            println!("az 0 ear {ear} s={s}: notch {n:+.1} dB, hump {hm:+.1} dB");
        }
        for w in v.windows(2) {
            assert!(w[1].0 > w[0].0, "notch must shrink: {v:?}");
            assert!(w[1].1 < w[0].1, "hump must shrink: {v:?}");
        }
        assert!(
            v[2].0 > 0.5 * v[0].0,
            "s=0.3 notch {:.1} vs {:.1}",
            v[2].0,
            v[0].0
        );
    }
}

/// Gate 4: level neutrality (D-016) for s = 0.5 and 0 with the bounds of
/// tests/levels.rs (calibration recomputed from the transformed set), plus the DAR sweep.
#[test]
fn level_neutral_for_reduced_strength() {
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
    let layouts = [
        ("mono", Layout::Mono, false),
        ("stereo off", Layout::Stereo, false),
        ("stereo on", Layout::Stereo, true),
        ("5.1", Layout::Surround51, false),
        ("7.1", Layout::Surround71, false),
    ];
    let mut fails = vec![];
    for (sname, h) in [("s=0.5", half()), ("s=0", zero())] {
        for (name, layout, upmix) in layouts {
            for (sig, shape) in standard_shapes() {
                let d = level_of(h, layout, upmix, Coherence::Decorrelated, shape, 128).unwrap();
                let (_, bf, bu) = bounds.iter().find(|b| b.0 == sig).copied().unwrap();
                let bound = if upmix { bu } else { bf };
                println!(
                    "{sname} {name:10} {sig:11}: L {:+.2} R {:+.2} dB (bound ±{bound})",
                    d[0], d[1]
                );
                if d.iter().any(|v| v.abs() > bound) {
                    fails.push(format!("{sname} {name} {sig}: {:+.2}/{:+.2}", d[0], d[1]));
                }
            }
        }
        // DAR sweep (H2), B=128, three pans.
        let n = period_for(FS);
        let sg = periodic_comb(Shape::pink(), n, FS, 7, NOISE_RMS, (3, 0));
        let al = periodic_comb(Shape::pink(), n, FS, 8, NOISE_RMS, (3, 1));
        let ar = periodic_comb(Shape::pink(), n, FS, 9, NOISE_RMS, (3, 2));
        let mut worst = 0.0f64;
        for &phi in &[0.0f64, 0.4, std::f64::consts::FRAC_PI_4] {
            for dar in [-100.0f64, -10.0, 0.0, 10.0, 100.0] {
                let gd = 10f64.powf(dar / 20.0) / (1.0 + 10f64.powf(dar / 10.0)).sqrt();
                let ga = 1.0 / (1.0 + 10f64.powf(dar / 10.0)).sqrt();
                let l: Vec<f32> = (0..n)
                    .map(|i| (gd * phi.cos() * sg[i] as f64 + ga * al[i] as f64) as f32)
                    .collect();
                let r: Vec<f32> = (0..n)
                    .map(|i| (gd * phi.sin() * sg[i] as f64 + ga * ar[i] as f64) as f32)
                    .collect();
                let (o, rf) =
                    powers(h, RenderConfig::new(Layout::Stereo, true, 128), &[l, r]).unwrap();
                let t = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
                if t.abs() > worst.abs() {
                    worst = t;
                }
                if t.abs() > 0.5 {
                    fails.push(format!("{sname} DAR {dar} phi {phi}: {t:+.2}"));
                }
            }
        }
        println!("{sname} DAR sweep worst {worst:+.2} dB (bound ±0.5)");
    }
    assert!(fails.is_empty(), "level bounds exceeded: {fails:#?}");
}

/// Gate 6 (data only): s < 1 adds no latency (lead trim and onset of the frontal pair
/// unchanged at the graph rate) and only a few partitions of IR length.
#[test]
fn no_added_latency() {
    let (a, b) = (kemar(), zero());
    println!(
        "trim {} -> {} samples, ir_len {} -> {}",
        a.report.trim.dropped,
        b.report.trim.dropped,
        a.set.ir_len(),
        b.set.ir_len()
    );
    let mut ra = Renderer::new(a, FS, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
    let rb = Renderer::new(b, FS, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
    assert_eq!(ra.latency_samples(), rb.latency_samples());
    ra.reset();
    let m = a.set.nearest(0.0, 0.0);
    for e in 0..2 {
        let (x, y) = (a.composite_ir(m, e), b.composite_ir(m, e));
        assert_eq!(onset(&x, 0.1), onset(&y, 0.1), "frontal onset ear {e}");
    }
    assert_eq!(a.report.trim.dropped, b.report.trim.dropped, "lead trim");
}
