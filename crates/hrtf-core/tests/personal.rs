//! Personalisation knobs `itd_scale` and `pinna_freq_scale` (D-160..D-166), and the
//! `PersonalSettings` API for `hrtfctl fit`. Gates: defaults bit-identical (1); ITD ratio
//! = s within 3 % or 5 us, near ear / median plane / lead trim / spectra / ILD unchanged
//! (2); notch centre moves by f within 5 %, ILD < 0.1 dB, ITD within the pinna.rs bound (3);
//! level neutrality D-016 at itd 0.8/1.2 and f 0.85/1.2 (4); no added latency (5);
//! API round trip and build time (6). Every check prints its numbers.
mod common;
use common::*;
use hrtf_core::itd::{scale_itd, ItdMeter, TAIL_EXTRA};
use hrtf_core::levels::*;
use hrtf_core::pinna::scale_pinna;
use hrtf_core::{default_hrir_path, HrirSet, Hrtf, Layout, PersonalSettings, PinnaParams};
use hrtf_core::{RenderConfig, Renderer, UpmixMode, TRIM_GUARD, TRIM_THRESH_DB};
use std::sync::OnceLock;

fn raw() -> &'static HrirSet {
    static R: OnceLock<HrirSet> = OnceLock::new();
    R.get_or_init(|| HrirSet::load(&default_hrir_path()).unwrap())
}

fn ps(itd: f64, f: f64) -> PersonalSettings {
    PersonalSettings {
        itd_scale: itd,
        pinna_freq_scale: f,
        ..PersonalSettings::default()
    }
}

fn built(itd: f64, f: f64) -> Hrtf {
    ps(itd, f).build(raw(), FS).unwrap()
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

/// Gate 1: the default settings (and explicit 1.0 values) skip both transforms: set, EQ
/// and output are bit-identical to `prepare` (whose goldens live in tests/room.rs and
/// tests/upmix_v2.rs); each knob alone does change the output.
#[test]
fn defaults_are_bit_identical() {
    let a = kemar();
    let d = PersonalSettings::default();
    assert!(d.is_identity());
    let b = PersonalSettings::new(1.0, 1.5, 1.0, 1.0)
        .unwrap()
        .build(raw(), FS)
        .unwrap();
    assert!(!b.report.pinna.applied && !b.report.itd.applied);
    assert_eq!(a.set.ir_len(), b.set.ir_len());
    for m in 0..a.set.len() {
        for e in 0..2 {
            assert!(a.set.ir(m, e) == b.set.ir(m, e), "IR m {m} ear {e}");
        }
    }
    assert!(a.eq_fir == b.eq_fir);
    let (hi, hf) = (built(1.2, 1.0), built(1.0, 1.15));
    for (name, cfg) in cases() {
        let (fa, fb) = (fingerprint(a, cfg), fingerprint(&b, cfg));
        let (fi, ff) = (fingerprint(&hi, cfg), fingerprint(&hf, cfg));
        println!(
            "{name:9}: default {fa:#018x} explicit {fb:#018x} itd1.2 {fi:#018x} f1.15 {ff:#018x}"
        );
        assert_eq!(fa, fb, "{name}");
        assert_ne!(fa, fi, "{name}: itd_scale must change the output");
        assert_ne!(fa, ff, "{name}: pinna_freq_scale must change the output");
    }
}

/// Band-passed (FFT brick wall 300-1400 Hz) time-domain cross-correlation lag of R vs L,
/// samples, parabolic interpolation, |lag| <= 60. Independent of `ItdMeter`.
fn xcorr_lag_bp(l: &[f64], r: &[f64], fs: f64) -> f64 {
    let nf = (2 * l.len().max(r.len())).next_power_of_two().max(8192);
    let bp = |x: &[f64]| -> Vec<f64> {
        let mut planner = realfft::RealFftPlanner::<f64>::new();
        let (f, i) = (planner.plan_fft_forward(nf), planner.plan_fft_inverse(nf));
        let mut t = f.make_input_vec();
        t[..x.len()].copy_from_slice(x);
        let mut c = f.make_output_vec();
        f.process(&mut t, &mut c).unwrap();
        for (k, v) in c.iter_mut().enumerate() {
            let fr = k as f64 * fs / nf as f64;
            if !(300.0..=1400.0).contains(&fr) {
                *v = num_complex::Complex::new(0.0, 0.0);
            }
        }
        i.process(&mut c, &mut t).unwrap();
        t.iter().map(|v| v / nf as f64).collect()
    };
    let (l, r) = (bp(l), bp(r));
    let cc = |lag: i64| -> f64 {
        let mut s = 0.0;
        for (i, &x) in l.iter().enumerate().take(nf / 2) {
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

/// 1/6-octave band level (dB) of `x` around `fc`, zero-padded FFT.
fn band_db(x: &[f64], fs: f64, fc: f64, width_oct: f64) -> f64 {
    let nf = 1 << 15;
    let mut planner = realfft::RealFftPlanner::<f64>::new();
    let f = planner.plan_fft_forward(nf);
    let mut t = f.make_input_vec();
    t[..x.len()].copy_from_slice(x);
    let mut c = f.make_output_vec();
    f.process(&mut t, &mut c).unwrap();
    let (lo, hi) = (
        fc / 2f64.powf(width_oct / 2.0),
        fc * 2f64.powf(width_oct / 2.0),
    );
    let (mut s, mut k) = (0.0, 0);
    for (i, v) in c.iter().enumerate() {
        let fr = i as f64 * fs / nf as f64;
        if fr >= lo && fr < hi {
            s += v.norm_sqr();
            k += 1;
        }
    }
    10.0 * (s / k.max(1) as f64).max(1e-300).log10()
}

const DIRS: [(f64, f64); 14] = [
    (15.0, 0.0),
    (30.0, 0.0),
    (45.0, 0.0),
    (60.0, 0.0),
    (90.0, 0.0),
    (120.0, 0.0),
    (150.0, 0.0),
    (-30.0, 0.0),
    (-90.0, 0.0),
    (-135.0, 0.0),
    (60.0, -30.0),
    (30.0, 40.0),
    (-120.0, 20.0),
    (100.0, 60.0),
];

/// Gate 2: measured LF ITD (independent band-passed xcorr) = s x original within 3 % or
/// 5 us at many directions, s in {0.7, 0.8, 1.2, 1.3}; near ear bit-identical; median plane
/// unchanged; 1/6-octave spectrum 100 Hz-20 kHz of every ear within 0.1 dB; broadband ILD
/// within 0.1 dB; common lead trim (native and 48 kHz) unchanged.
#[test]
fn itd_scales_by_s() {
    let raw = raw();
    let fs = raw.sample_rate();
    let us = 1e6 / fs;
    let mut native_trim = raw.clone();
    let t0 = native_trim.trim_common_lead(TRIM_THRESH_DB, TRIM_GUARD);
    let mut meter = ItdMeter::new(raw.ir_len(), fs);
    let (mut worst_err, mut worst_spec, mut worst_ild) = (0.0f64, 0.0f64, 0.0f64);
    for s in [0.7, 0.8, 1.2, 1.3] {
        let (set, rep) = scale_itd(raw, s).unwrap();
        println!(
            "s={s}: len {} -> {}, max ITD {:.1} us, max shift {:+.2} smp, head loss {:.1} dB re louder ear, tail cut {:.1} dB, {:.0} ms",
            rep.from_len, rep.to_len, rep.max_itd_us, rep.max_shift, rep.worst_head_db, rep.worst_tail_db, rep.ms
        );
        assert!(rep.to_len <= rep.from_len + TAIL_EXTRA + 10);
        assert!(rep.worst_tail_db <= -100.0);
        let mut tr = set.clone();
        let t1 = tr.trim_common_lead(TRIM_THRESH_DB, TRIM_GUARD);
        println!(
            "  native lead trim {} -> {} (lead_pair {} -> {})",
            t0.dropped, t1.dropped, t0.lead_pair, t1.lead_pair
        );
        assert_eq!(t0.dropped, t1.dropped, "s={s}: native lead trim");
        for &(az, el) in &DIRS {
            let m = raw.nearest(az, el);
            let (l0, r0) = (raw.ir(m, 0), raw.ir(m, 1));
            let (l1, r1) = (set.ir(m, 0), set.ir(m, 1));
            let (a0, a1) = (xcorr_lag_bp(l0, r0, fs) * us, xcorr_lag_bp(l1, r1, fs) * us);
            let want = s * a0;
            let err = (a1 - want).abs();
            let tol = (0.03 * want.abs()).max(5.0);
            worst_err = worst_err.max(err / tol);
            // Near ear (earlier): unchanged bit for bit.
            let tau = meter.itd(l0, r0);
            let near = if tau > 0.0 { 0 } else { 1 };
            let n = raw.ir_len();
            assert!(raw.ir(m, near) == &set.ir(m, near)[..n], "near ear m {m}");
            assert!(set.ir(m, near)[n..].iter().all(|&v| v == 0.0));
            // Spectrum of both ears, 1/6 octave, 100 Hz-20 kHz.
            let mut ws = 0.0f64;
            for ear in 0..2 {
                for k in 0..44 {
                    let fc = 100.0 * 2f64.powf(k as f64 / 6.0);
                    if fc > 20000.0 {
                        break;
                    }
                    let d = band_db(set.ir(m, ear), fs, fc, 1.0 / 6.0)
                        - band_db(raw.ir(m, ear), fs, fc, 1.0 / 6.0);
                    ws = ws.max(d.abs());
                }
            }
            worst_spec = worst_spec.max(ws);
            let dild = 10.0 * (e(l1) / e(r1)).log10() - 10.0 * (e(l0) / e(r0)).log10();
            worst_ild = worst_ild.max(dild.abs());
            println!(
                "  az {az:+5} el {el:+3}: ITD {a0:+7.1} -> {a1:+7.1} us (want {want:+7.1}, ratio {:.4}), spec {ws:.4} dB, ILD {dild:+.4} dB",
                if a0.abs() > 1.0 { a1 / a0 } else { f64::NAN }
            );
            assert!(
                err <= tol,
                "s={s} az {az} el {el}: ITD {a1:.1} vs {want:.1} us"
            );
            assert!(
                ws < 0.1,
                "s={s} az {az} el {el}: spectrum changed {ws:.3} dB"
            );
            assert!(dild.abs() < 0.1, "s={s} az {az} el {el}: ILD {dild:.3} dB");
        }
        // Median plane: |ITD| ~ 0 -> unchanged.
        for (az, el) in [
            (0.0, 0.0),
            (180.0, 0.0),
            (0.0, 40.0),
            (0.0, 90.0),
            (180.0, 30.0),
        ] {
            let m = raw.nearest(az, el);
            let tau = meter.itd(raw.ir(m, 0), raw.ir(m, 1)) * us;
            let n = raw.ir_len();
            let same = (0..2).all(|ear| raw.ir(m, ear) == &set.ir(m, ear)[..n]);
            let a1 = xcorr_lag_bp(set.ir(m, 0), set.ir(m, 1), fs) * us;
            println!("  median az {az} el {el}: tau {tau:+.2} us, ITD after {a1:+.2} us, identical {same}");
            assert!(a1.abs() <= tau.abs() * 1.3 + 0.5);
        }
        // Graph rate: same trim, ITD scaled on the equalised composite.
        let h = built(s, 1.0);
        println!(
            "  48 kHz: trim {} -> {}, ir_len {} -> {}",
            kemar().report.trim.dropped,
            h.report.trim.dropped,
            kemar().set.ir_len(),
            h.set.ir_len()
        );
        assert_eq!(
            kemar().report.trim.dropped,
            h.report.trim.dropped,
            "48k trim"
        );
        for az in [45.0, 90.0, -120.0] {
            let m = h.set.nearest(az, 0.0);
            let k = kemar();
            let a0 = xcorr_lag_bp(&k.composite_ir(m, 0), &k.composite_ir(m, 1), FS) * 1e6 / FS;
            let a1 = xcorr_lag_bp(&h.composite_ir(m, 0), &h.composite_ir(m, 1), FS) * 1e6 / FS;
            println!(
                "  48 kHz composite az {az}: {a0:+.1} -> {a1:+.1} us (ratio {:.4})",
                a1 / a0
            );
            assert!((a1 - s * a0).abs() <= (0.03 * (s * a0).abs()).max(5.0));
        }
    }
    println!(
        "worst: ITD error {worst_err:.3} of tolerance, spectrum {worst_spec:.4} dB, ILD {worst_ild:.4} dB"
    );
}

/// Pre-ringing (lead-trim criterion, -60 dB re the louder ear): no far ear's -60 dB lead
/// moves before the set's common lead (so the trim is unchanged, gated in
/// `itd_scales_by_s`), and the energy more than 3 samples before (original lead + shift)
/// is <= -60 dB. The lead's own shift is printed (data: it is ill-conditioned where the
/// pre-arrival 16-bit noise alone nearly reaches -60 dB, e.g. az 20 el 20). The
/// causal allpass has no pre-ringing; what arrives early is its HF dispersion (group
/// delay 0.8-1.4 samples short at 15-22 kHz for the largest fractional part) on steep
/// full-band onsets near the median plane. The energy before the ideal lead itself is
/// printed (data: one or two near-Nyquist samples).
#[test]
fn itd_no_pre_ringing() {
    let raw = raw();
    let lead = |x: &[f64], lim: f64| -> usize {
        let mut acc = 0.0;
        for (i, v) in x.iter().enumerate() {
            acc += v * v;
            if acc > lim {
                return i;
            }
        }
        x.len()
    };
    let thr = 10f64.powf(TRIM_THRESH_DB / 10.0);
    let mut c = raw.clone();
    let common = c.trim_common_lead(TRIM_THRESH_DB, TRIM_GUARD).lead_pair;
    let mut meter = ItdMeter::new(raw.ir_len(), raw.sample_rate());
    for s in [0.7, 1.3] {
        let (set, _) = scale_itd(raw, s).unwrap();
        let (mut worst_early, mut min_lead, mut worst_pre, mut worst_pre3) =
            (0.0f64, usize::MAX, 0.0f64, 0.0f64);
        for m in 0..raw.len() {
            let ep = e(raw.ir(m, 0)).max(e(raw.ir(m, 1)));
            let tau = meter.itd(raw.ir(m, 0), raw.ir(m, 1));
            let far = if tau > 0.0 { 1 } else { 0 };
            let d = (s - 1.0) * tau.abs();
            let l0 = lead(raw.ir(m, far), thr * ep) as f64;
            let l1 = lead(set.ir(m, far), thr * ep);
            min_lead = min_lead.min(l1);
            let ideal = (l0 + d).floor().max(0.0) as usize;
            worst_pre = worst_pre.max(e(&set.ir(m, far)[..ideal]) / ep);
            worst_pre3 = worst_pre3.max(e(&set.ir(m, far)[..ideal.saturating_sub(3)]) / ep);
            // How much earlier than the ideal shifted lead (samples).
            worst_early = worst_early.max(l0 + d - l1 as f64);
        }
        println!(
            "s={s}: far-ear energy before lead + shift <= {:.2} dB, before lead + shift - 3 <= {:.2} dB re louder ear; -60 dB lead at most {worst_early:.2} samples earlier than lead + shift; earliest far lead {min_lead} (common lead {common})",
            10.0 * worst_pre.log10(),
            10.0 * worst_pre3.log10()
        );
        assert!(
            10.0 * worst_pre3.log10() <= TRIM_THRESH_DB,
            "s={s}: early energy"
        );
        assert!(min_lead >= common);
    }
}

/// Frequency of the deepest point of the 1/24-octave smoothed magnitude of `x` in [lo, hi].
fn notch_centre(x: &[f64], fs: f64, lo: f64, hi: f64) -> f64 {
    let mut best = (0.0, f64::MAX);
    let steps = 400;
    for i in 0..=steps {
        let f = lo * (hi / lo).powf(i as f64 / steps as f64);
        let v = band_db(x, fs, f, 1.0 / 24.0);
        if v < best.1 {
            best = (f, v);
        }
    }
    best.0
}

/// Gate 3: the frontal 6-10 kHz notch centre moves by f (native IR and the equalised
/// 48 kHz composite) within 5 %; broadband ILD change < 0.1 dB everywhere; LF ITD change
/// within the pinna.rs bound (15 us); 10 %-of-peak onsets within 1 sample (min-phase
/// correction of a steep onset: KEMAR f = 0.8 moves one IR by one sample).
#[test]
fn freq_scale_moves_notch() {
    let raw = raw();
    let fs = raw.sample_rate();
    let m0 = raw.nearest(0.0, 0.0);
    let (c0l, c0r) = (
        notch_centre(raw.ir(m0, 0), fs, 5500.0, 11000.0),
        notch_centre(raw.ir(m0, 1), fs, 5500.0, 11000.0),
    );
    let k = kemar();
    let mk = k.set.nearest(0.0, 0.0);
    let cc0 = notch_centre(&k.composite_ir(mk, 0), FS, 5500.0, 11000.0);
    println!("f=1: frontal notch L {c0l:.0} Hz R {c0r:.0} Hz, composite L {cc0:.0} Hz");
    let mut meter = ItdMeter::new(4 * raw.ir_len(), fs);
    for f in [0.8, 0.85, 1.15, 1.2, 1.25] {
        let p = PinnaParams {
            freq_scale: f,
            ..PinnaParams::default()
        };
        let (set, rep) = scale_pinna(raw, &p).unwrap();
        let (lo, hi) = (5500.0 * f, 11000.0 * f);
        let (cl, cr) = (
            notch_centre(set.ir(m0, 0), fs, lo, hi),
            notch_centre(set.ir(m0, 1), fs, lo, hi),
        );
        let h = built(1.0, f);
        let cc = notch_centre(&h.composite_ir(mk, 0), FS, lo, hi);
        println!(
            "f={f}: len {} -> {} ({:.0} ms), notch L {cl:.0} ({:.4}) R {cr:.0} ({:.4}), composite {cc:.0} ({:.4})",
            rep.from_len, rep.to_len, rep.ms, cl / c0l, cr / c0r, cc / cc0
        );
        if (0.85..=1.2).contains(&f) {
            for (r, what) in [(cl / c0l, "L"), (cr / c0r, "R"), (cc / cc0, "composite")] {
                assert!((r / f - 1.0).abs() < 0.05, "f={f} {what}: ratio {r:.3}");
            }
        }
        let (mut wild, mut witd, mut wons) = (0.0f64, 0.0f64, 0i64);
        for m in 0..raw.len() {
            let (l0, r0, l1, r1) = (raw.ir(m, 0), raw.ir(m, 1), set.ir(m, 0), set.ir(m, 1));
            let dild = 10.0 * (e(l1) / e(r1)).log10() - 10.0 * (e(l0) / e(r0)).log10();
            wild = wild.max(dild.abs());
            let ditd = (meter.itd(l1, r1) - meter.itd(l0, r0)).abs() * 1e6 / fs;
            witd = witd.max(ditd);
            for ear in 0..2 {
                let d = onset(set.ir(m, ear), 0.1) as i64 - onset(raw.ir(m, ear), 0.1) as i64;
                wons = wons.max(d.abs());
            }
        }
        println!(
            "  all {} directions: |dILD| <= {wild:.4} dB, |dITD| <= {witd:.2} us, |d onset(10 %)| <= {wons} samples",
            raw.len()
        );
        assert!(wons <= 1, "f={f}: onset moved {wons} samples");
        assert!(wild < 0.1, "f={f}: ILD {wild:.3}");
        assert!(witd < 15.0, "f={f}: ITD {witd:.2} us");
    }
    // Combined with strength: freq-scale first, then strength: notch moves AND shrinks.
    let comb = PinnaParams {
        strength: 0.5,
        freq_scale: 1.15,
        ..PinnaParams::default()
    };
    let (sc, _) = scale_pinna(raw, &comb).unwrap();
    let (s5, _) = scale_pinna(
        raw,
        &PinnaParams {
            strength: 0.5,
            ..PinnaParams::default()
        },
    )
    .unwrap();
    let (fo, _) = scale_pinna(
        raw,
        &PinnaParams {
            freq_scale: 1.15,
            ..PinnaParams::default()
        },
    )
    .unwrap();
    let depth = |x: &[f64], c: f64| band_db(x, fs, c, 1.0 / 6.0) - band_db(x, fs, 1000.0, 1.0);
    let cc = notch_centre(sc.ir(m0, 0), fs, 6300.0, 12600.0);
    let (d_c, d_f, d_s, d_0) = (
        depth(sc.ir(m0, 0), cc),
        depth(
            fo.ir(m0, 0),
            notch_centre(fo.ir(m0, 0), fs, 6300.0, 12600.0),
        ),
        depth(
            s5.ir(m0, 0),
            notch_centre(s5.ir(m0, 0), fs, 5500.0, 11000.0),
        ),
        depth(raw.ir(m0, 0), c0l),
    );
    println!(
        "combined s=0.5 f=1.15: centre {cc:.0} Hz ({:.4}), depth re 1 kHz: measured {d_0:+.1}, f only {d_f:+.1}, s only {d_s:+.1}, both {d_c:+.1} dB",
        cc / c0l
    );
    assert!((cc / c0l / 1.15 - 1.0).abs() < 0.05);
    assert!(d_c > d_f + 1.0, "strength must shrink the moved notch");
}

/// Gate 4: level neutrality (D-016) with the bounds of tests/levels.rs / tests/pinna.rs
/// (calibration recomputed from the transformed set) plus the DAR sweep, for itd_scale
/// 0.8 / 1.2 and pinna_freq_scale 0.85 / 1.2. One per-octave COLORATION bound is exceeded
/// and only printed: f = 0.85, stereo upmix, 4 kHz octave (by <= 0.17 dB with `xfade`, D-165 / D-203).
#[test]
fn level_neutral_personal() {
    let bounds: [(&str, f64, f64); 8] = [
        ("white", 2.3, 2.5),
        ("pink", 0.1, 0.5),
        ("oct 125 Hz", 1.5, 1.5),
        ("oct 1 kHz", 2.5, 2.5),
        ("oct 4 kHz", 2.0, 4.75), // upmix 4.0 -> 4.75: D-203 (tests/levels.rs)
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
    let (mut fails, mut known) = (vec![], vec![]);
    for (sname, itd, f) in [
        ("itd=0.8", 0.8, 1.0),
        ("itd=1.2", 1.2, 1.0),
        ("f=0.85", 1.0, 0.85),
        ("f=1.2", 1.0, 1.2),
    ] {
        let h = built(itd, f);
        let mut worst_pink = 0.0f64;
        for (name, layout, upmix) in layouts {
            for (sig, shape) in standard_shapes() {
                let d = level_of(&h, layout, upmix, Coherence::Decorrelated, shape, 128).unwrap();
                let (_, bf, bu) = bounds.iter().find(|b| b.0 == sig).copied().unwrap();
                let bound = if upmix { bu } else { bf };
                if sig == "pink" {
                    worst_pink = worst_pink.max(d[0].abs()).max(d[1].abs());
                }
                println!(
                    "{sname} {name:10} {sig:11}: L {:+.2} R {:+.2} dB (bound ±{bound})",
                    d[0], d[1]
                );
                if d.iter().any(|v| v.abs() > bound) {
                    let msg = format!("{sname} {name} {sig}: {:+.2}/{:+.2}", d[0], d[1]);
                    // The one known exceed (D-165): the moved notch lowers the 4 kHz octave
                    // of the upmix (KEMAR -3.42/-3.64 -> -3.94/-4.17 vs 4.0 with `bin`;
                    // `xfade`, D-203: -4.10/-4.25 -> -4.68/-4.84 vs 4.75): coloration of the
                    // transform itself, not a level error (pink stays < 0.1 dB).
                    // D-240 (pan image law): decorrelated content's fluctuating direct share
                    // lands nearer the front, where KEMAR's 4 kHz octave is lower: KEMAR
                    // -4.10/-4.25 -> -4.48/-4.43 (inside 4.75), this item -4.68/-4.84 ->
                    // -5.06/-4.97, so its allowance is 0.5 (was 0.25). Pink unchanged.
                    if (sname, name, sig) == ("f=0.85", "stereo on", "oct 4 kHz")
                        && d.iter().all(|v| v.abs() <= bound + 0.5)
                    {
                        println!("  KNOWN EXCEED (D-165, not gated): {msg}");
                        known.push(msg);
                    } else {
                        fails.push(msg);
                    }
                }
            }
        }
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
                    powers(&h, RenderConfig::new(Layout::Stereo, true, 128), &[l, r]).unwrap();
                let t = 10.0 * ((o[0] + o[1]) / (rf[0] + rf[1])).log10();
                if t.abs() > worst.abs() {
                    worst = t;
                }
                if t.abs() > 0.5 {
                    fails.push(format!("{sname} DAR {dar} phi {phi}: {t:+.2}"));
                }
            }
        }
        println!(
            "{sname}: worst pink {worst_pink:.2} dB, DAR sweep worst {worst:+.2} dB (bound ±0.5)"
        );
    }
    println!("known exceeds (D-165): {known:?}");
    assert!(fails.is_empty(), "level bounds exceeded: {fails:#?}");
}

/// Gate 5: no added latency at the extremes: renderer latency and the frontal composite
/// onset unchanged; 48 kHz lead trim unchanged for itd_scale, within 1 sample for
/// pinna_freq_scale (KEMAR f = 1.25: 18 -> 17, the min-phase correction lifts the
/// pre-arrival noise just past -60 dB: +1 sample = +21 us onset; D-165); reports IR length.
#[test]
fn no_added_latency_personal() {
    let a = kemar();
    let mut ra = Renderer::new(a, FS, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
    ra.reset();
    for (itd, f) in [(0.7, 1.0), (1.3, 1.0), (1.0, 0.8), (1.0, 1.25), (1.3, 1.25)] {
        let b = built(itd, f);
        let rb = Renderer::new(&b, FS, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
        println!(
            "itd {itd} f {f}: trim {} -> {}, ir_len {} -> {}, latency {} -> {}",
            a.report.trim.dropped,
            b.report.trim.dropped,
            a.set.ir_len(),
            b.set.ir_len(),
            ra.latency_samples(),
            rb.latency_samples()
        );
        assert_eq!(ra.latency_samples(), rb.latency_samples());
        let dt = a.report.trim.dropped as i64 - b.report.trim.dropped as i64;
        if f == 1.0 {
            assert_eq!(dt, 0, "lead trim");
        } else {
            assert!(dt.abs() <= 1, "lead trim");
        }
        let m = a.set.nearest(0.0, 0.0);
        for e in 0..2 {
            let d =
                onset(&b.composite_ir(m, e), 0.1) as i64 - onset(&a.composite_ir(m, e), 0.1) as i64;
            // A smaller trim shifts everything later by the same samples.
            assert_eq!(d, dt, "frontal onset ear {e}");
        }
    }
}

/// Gate 6: the API for `hrtfctl fit`: validating constructor, key access, TOML lines
/// that round-trip, and the build time per trial (target <= 0.5 s; printed, not gated:
/// the host is shared).
#[test]
fn personal_settings_api() {
    let d = PersonalSettings::default();
    assert_eq!(
        d.to_string(),
        "pinna_strength = 1.0\npinna_smooth_oct = 1.5\nitd_scale = 1.0\npinna_freq_scale = 1.0\n"
    );
    let p = PersonalSettings::new(0.6, 1.5, 1.15, 0.9).unwrap();
    let mut q = PersonalSettings::default();
    for line in p.to_string().lines() {
        let (k, v) = line.split_once(" = ").unwrap();
        q.set(k, v.parse().unwrap()).unwrap();
    }
    assert_eq!(p, q);
    assert!(q.set("itd_scal", 1.0).is_err());
    // Invalid values never print as keys.
    for (k, v) in [
        ("itd_scale", f64::NAN),
        ("pinna_freq_scale", f64::INFINITY),
        ("pinna_strength", 2.0),
    ] {
        let mut b = PersonalSettings::default();
        b.set(k, v).unwrap();
        let t = b.to_string();
        println!("{k} = {v}: {t:?}");
        assert!(
            t.starts_with("# invalid: ") && t.lines().count() == 1 && t.contains(k),
            "{t}"
        );
    }
    for (bad, key) in [
        ((1.0, 1.5, 0.69, 1.0), "itd_scale"),
        ((1.0, 1.5, 1.31, 1.0), "itd_scale"),
        ((1.0, 1.5, 1.0, 0.79), "pinna_freq_scale"),
        ((1.0, 1.5, 1.0, 1.26), "pinna_freq_scale"),
        ((1.0, 1.5, f64::NAN, 1.0), "itd_scale"),
        ((1.1, 1.5, 1.0, 1.0), "pinna_strength"),
    ] {
        let e = PersonalSettings::new(bad.0, bad.1, bad.2, bad.3).unwrap_err();
        println!("{bad:?}: {e}");
        assert!(e.contains(key) && e.contains("allowed"), "{e}");
        let s = PersonalSettings {
            pinna_strength: bad.0,
            pinna_smooth_oct: bad.1,
            itd_scale: bad.2,
            pinna_freq_scale: bad.3,
        };
        assert!(s.build(raw(), FS).is_err());
    }
    for (name, s) in [
        ("identity", PersonalSettings::default()),
        ("itd 1.3", ps(1.3, 1.0)),
        ("f 0.8", ps(1.0, 0.8)),
        ("all", PersonalSettings::new(0.5, 1.5, 1.3, 1.25).unwrap()),
        (
            "all low",
            PersonalSettings::new(0.5, 1.5, 0.7, 0.8).unwrap(),
        ),
    ] {
        let t = std::time::Instant::now();
        let h = s.build(raw(), FS).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let tr = std::time::Instant::now();
        let _r = Renderer::new(&h, FS, RenderConfig::new(Layout::Stereo, true, 128)).unwrap();
        println!(
            "build {name:9}: {ms:.0} ms (pinna {:.0} ms, itd {:.0} ms), ir_len {}, + stereo upmix Renderer::new {:.0} ms",
            h.report.pinna.ms,
            h.report.itd.ms,
            h.set.ir_len(),
            tr.elapsed().as_secs_f64() * 1e3
        );
    }
}

/// ITD post-check (review follow-up): with 64-tap IRs (KEMAR cut to 64 samples, where a
/// pure far-ear delay can miss s by ~6 %), `scale_itd` either meets max(3 %, 5 us) at every
/// direction (verified independently) or returns the ITD-check error; KEMAR at 44.1, 48 and
/// 96 kHz passes at 0.7 and 1.3 (worst error printed).
#[test]
fn itd_post_check() {
    let raw = raw();
    let irs: Vec<[Vec<f64>; 2]> = (0..raw.len())
        .map(|m| [raw.ir(m, 0)[..64].to_vec(), raw.ir(m, 1)[..64].to_vec()])
        .collect();
    let short =
        HrirSet::from_parts("kemar64", raw.sample_rate(), raw.positions().to_vec(), &irs).unwrap();
    for s in [0.7, 1.3] {
        match scale_itd(&short, s) {
            Ok((set, rep)) => {
                println!(
                    "64 taps s={s}: passed, worst ITD error {:.2} us",
                    rep.worst_itd_err_us
                );
                let mut m0 = ItdMeter::new(64, raw.sample_rate());
                let mut m1 = ItdMeter::new(set.ir_len(), raw.sample_rate());
                for m in 0..set.len() {
                    let want = s * m0.itd(short.ir(m, 0), short.ir(m, 1));
                    let got = m1.itd(set.ir(m, 0), set.ir(m, 1));
                    let tol = (0.03 * want.abs()).max(5e-6 * raw.sample_rate());
                    assert!((got - want).abs() <= tol + 1e-9, "m {m}");
                }
            }
            Err(e) => {
                println!("64 taps s={s}: error (as allowed): {e}");
                assert!(e.to_string().contains("ITD check failed"), "{e}");
            }
        }
    }
    for rate in [44100.0, 48000.0, 96000.0] {
        let set = if rate == raw.sample_rate() {
            raw.clone()
        } else {
            raw.resampled(rate).unwrap().0
        };
        for s in [0.7, 1.3] {
            let (_, rep) = scale_itd(&set, s).unwrap();
            println!(
                "KEMAR {rate} Hz s={s}: {} directions, worst ITD error {:.2} us",
                set.len(),
                rep.worst_itd_err_us
            );
        }
    }
}
