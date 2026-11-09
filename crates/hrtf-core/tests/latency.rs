//! Latency, layout mapping, lead trim and transient (click) integrity.
//!
//! Latency accounting (D-009, D-020): `process()` is block-in/block-out with zero
//! algorithmic delay. An impulse at input sample n0 appears at output sample
//! n0 + (onset of the equalised HRIR), exactly. System latency = host block + HRIR onset;
//! the common pre-onset lead of the set has been trimmed to TRIM_GUARD samples.
mod common;
use common::*;
use hrtf_core::layout::{resolve, wrap_deg, Layout};
use hrtf_core::{Renderer, TRIM_GUARD, TRIM_THRESH_DB};

#[test]
fn impulse_appears_with_zero_extra_latency() {
    let h = kemar();
    let set = &h.set;
    for &b in &[64usize, 128, 256] {
        for layout in [
            Layout::Mono,
            Layout::Stereo,
            Layout::Surround51,
            Layout::Surround71,
        ] {
            let spk = resolve(layout, set);
            let r0 = Renderer::new(h, FS, cfg_nosplit(layout, false, b)).unwrap();
            assert_eq!(r0.latency_samples(), 0);
            for (s, si) in spk.iter().zip(&r0.info().sources) {
                assert_eq!(s.measurement, si.measurement);
                let mut r = Renderer::new(h, FS, cfg_nosplit(layout, false, b)).unwrap();
                let n0 = 3 * b + 17; // not block aligned
                let n = (n0 + set.ir_len() + h.eq_fir.len()).div_ceil(b) * b + b;
                let mut inputs = vec![vec![0.0f32; n]; layout.channels()];
                inputs[s.channel][n0] = 1.0;
                let (ol, or) = run(&mut r, &inputs);
                for (ear, y) in [&ol, &or].into_iter().enumerate() {
                    let hc = composite(s.measurement, ear, si.gain);
                    let mut err = 0.0f64;
                    for (i, v) in y.iter().enumerate() {
                        let want = if i >= n0 && i - n0 < hc.len() {
                            hc[i - n0]
                        } else {
                            0.0
                        };
                        err = err.max((*v as f64 - want).abs());
                    }
                    let rel = db(err / peak(&hc));
                    assert!(
                        rel < -110.0,
                        "{} ch{} ear{ear} B={b}: err {rel:.1} dB re peak",
                        layout.name(),
                        s.channel
                    );
                    let yd: Vec<f64> = y.iter().map(|v| *v as f64).collect();
                    assert_eq!(onset(&yd, 0.1), n0 + onset(&hc, 0.1));
                }
            }
        }
    }
}

/// L6: the common lead is trimmed with the same N for every IR (relative timing kept),
/// the dropped energy respects the threshold, and nothing more can be trimmed.
#[test]
fn common_lead_trim() {
    let h = kemar();
    let t = h.report.trim;
    println!(
        "trim @48k: lead {} -> dropped {} samples ({:.3} ms), worst dropped {:.1} dB re louder ear, \
         {:.1} dB re own IR; strict per-IR lead {}",
        t.lead_pair, t.dropped, t.ms, t.worst_pair_db, t.worst_ir_db, t.lead_strict
    );
    assert_eq!(t.guard, TRIM_GUARD);
    assert_eq!(t.dropped, t.lead_pair - TRIM_GUARD);
    assert!(
        t.dropped >= 10,
        "expected ~0.4 ms of lead, got {}",
        t.dropped
    );
    assert!(t.worst_pair_db <= TRIM_THRESH_DB);
    // Re-trimming the trimmed set finds exactly the guard left.
    let mut s2 = h.set.clone();
    let t2 = s2.trim_common_lead(TRIM_THRESH_DB, TRIM_GUARD);
    assert_eq!(t2.lead_pair, TRIM_GUARD);
    assert_eq!(t2.dropped, 0);
    // Relative timing: ITD (onset difference) of a lateral source is unchanged vs the
    // untrimmed set (both sets are at 48 kHz).
    let raw = hrtf_core::HrirSet::load(&hrtf_core::default_hrir_path()).unwrap();
    let (raw48, _) = raw.resampled(FS).unwrap();
    let m = h.set.nearest(90.0, 0.0);
    for ear in 0..2 {
        assert_eq!(
            onset(raw48.ir(m, ear), 0.1),
            onset(h.set.ir(m, ear), 0.1) + t.dropped
        );
        assert_eq!(&raw48.ir(m, ear)[t.dropped..], h.set.ir(m, ear));
    }
}

#[test]
fn layout_angles_map_to_exact_kemar_directions() {
    let set = &kemar().set;
    let expect: &[(Layout, &[f64])] = &[
        (Layout::Mono, &[0.0]),
        (Layout::Stereo, &[30.0, -30.0]),
        (Layout::Surround51, &[30.0, -30.0, 0.0, 110.0, -110.0]),
        (
            Layout::Surround71,
            &[30.0, -30.0, 0.0, 150.0, -150.0, 90.0, -90.0],
        ),
    ];
    for (layout, angles) in expect {
        let r = resolve(*layout, set);
        let got: Vec<f64> = r.iter().map(|s| s.used_az_deg).collect();
        assert_eq!(&got, angles, "{}", layout.name());
        assert!(r.iter().all(|s| s.used_el_deg == 0.0));
        assert_eq!(
            layout.channels(),
            r.len() + layout.lfe_index().map_or(0, |_| 1)
        );
    }
    assert_eq!(Layout::Surround71.lfe_index(), Some(3));
    assert_eq!(Layout::Surround51.lfe_index(), Some(3));
    assert_eq!(wrap_deg(270.0), -90.0);
    // Left speakers: left ear earlier and louder; right speakers: mirrored.
    for s in resolve(Layout::Surround71, set) {
        let l = set.ir(s.measurement, 0);
        let rr = set.ir(s.measurement, 1);
        let el: f64 = l.iter().map(|v| v * v).sum();
        let er: f64 = rr.iter().map(|v| v * v).sum();
        if s.used_az_deg > 0.0 {
            assert!(
                el > er && onset(l, 0.1) < onset(rr, 0.1),
                "az {}",
                s.used_az_deg
            );
        } else if s.used_az_deg < 0.0 {
            assert!(
                er > el && onset(rr, 0.1) < onset(l, 0.1),
                "az {}",
                s.used_az_deg
            );
        }
    }
}

/// Click train through the fixed-speaker path: output must be exactly clicks * (gain *
/// HRIR * EQ) — nothing before each click's onset, no smear.
#[test]
fn click_train_not_smeared_fixed_speakers() {
    let h = kemar();
    for &b in &[64usize, 128, 256] {
        let layout = Layout::Surround71;
        let mut r = Renderer::new(h, FS, cfg_nosplit(layout, false, b)).unwrap();
        let n = b * (72000 / b);
        let mut inputs = vec![vec![0.0f32; n]; 8];
        let spk = resolve(layout, &h.set);
        let gains: Vec<f64> = r.info().sources.iter().map(|s| s.gain).collect();
        let mut clicks = vec![];
        for (i, s) in spk.iter().enumerate() {
            let t = 1000 + i * 9000 + (i * 37) % b;
            inputs[s.channel][t] = 0.5;
            clicks.push(t);
        }
        let (ol, or) = run(&mut r, &inputs);
        for (ear, y) in [&ol, &or].into_iter().enumerate() {
            let mut want = vec![0.0f64; n];
            for (s, g) in spk.iter().zip(&gains) {
                conv_add(
                    &inputs[s.channel],
                    &composite(s.measurement, ear, *g),
                    &mut want,
                );
            }
            let err = y
                .iter()
                .zip(&want)
                .fold(0.0f64, |a, (v, w)| a.max((*v as f64 - w).abs()));
            let rel = db(err / peak(&want));
            assert!(rel < -110.0, "B={b} ear{ear}: {rel:.1} dB re peak");
            // Before each click (the previous click's response has ended) output is 0.
            // Gate: f32 rounding floor of the HRIR + EQ cascade (measured <= -123 dB re
            // peak; the old 1e-7 absolute gate was -128 dB re that test's peak, D-022).
            for &t in &clicks {
                let pre = y[t - 400..t].iter().fold(0.0f32, |m, v| m.max(v.abs())) as f64;
                let rel = db(pre / peak(&want));
                assert!(
                    rel < -115.0,
                    "B={b} ear{ear}: pre-ring {rel:.1} dB before click at {t}"
                );
            }
        }
    }
}
