//! Diffuse-field EQ result (D-017, 24 dB LF cap): the solid-angle-weighted diffuse-field
//! power of the HRIR set AFTER the EQ FIR, in 1/3-octave bands (same computation as
//! `hrtfctl info`), stays flat. Bounds = measured (2026-11-02, KEMAR, 48 kHz) + margin.
mod common;
use common::*;
use hrtf_core::eq::solid_angle_weights;
use realfft::RealFftPlanner;

const CENTRES: [f64; 31] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0,
    500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0,
    8000.0, 10000.0, 12500.0, 16000.0, 20000.0,
];

/// Mean of `p` (per rfft bin) over the 1/3-octave band around `fc`, dB.
fn band_db(p: &[f64], df: f64, fc: f64) -> f64 {
    let (lo, hi) = (fc * 2f64.powf(-1.0 / 6.0), fc * 2f64.powf(1.0 / 6.0));
    let (mut s, mut n) = (0.0, 0usize);
    for (k, v) in p.iter().enumerate() {
        let f = k as f64 * df;
        if f >= lo && f < hi {
            s += v;
            n += 1;
        }
    }
    10.0 * (s / n.max(1) as f64).max(1e-300).log10()
}

#[test]
fn equalised_diffuse_field_is_flat() {
    let h = kemar();
    let set = &h.set;
    let nf = (FS as usize).next_power_of_two() * 2;
    let df = FS / nf as f64;
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(nf);
    let mut tbuf = fft.make_input_vec();
    let mut cbuf = fft.make_output_vec();
    let mut spec = |x: &[f64]| -> Vec<f64> {
        tbuf.fill(0.0);
        tbuf[..x.len()].copy_from_slice(x);
        fft.process(&mut tbuf, &mut cbuf).unwrap();
        cbuf.iter().map(|c| c.norm_sqr()).collect()
    };
    let g2 = spec(&h.eq_fir);
    let w = solid_angle_weights(set.positions());
    let mut dfp = vec![0.0f64; nf / 2 + 1];
    for (m, wm) in w.iter().enumerate() {
        for ear in 0..2 {
            for (a, v) in dfp.iter_mut().zip(spec(set.ir(m, ear))) {
                *a += 0.5 * wm * v;
            }
        }
    }
    let after: Vec<f64> = dfp.iter().zip(&g2).map(|(a, b)| a * b).collect();
    let mut fails = vec![];
    for &fc in &CENTRES {
        let d = band_db(&after, df, fc);
        // Measured: 20-40 Hz -0.42..-0.24 (D-017 "within 0.5 dB"); 50 Hz-10 kHz worst
        // +0.61 (2.5 kHz), +0.60 (8 kHz); 12.5 kHz +1.08 (the 1/3-oct Hann smoothing of
        // the design curve vs band power over KEMAR's steep 12-16 kHz slope); 16 kHz -0.46;
        // 20 kHz +0.65 (held outside the band). Bounds: measured + ~0.1 dB.
        let bound = match fc {
            f if f < 50.0 => 0.5,
            f if f <= 10000.0 => 0.7,
            f if f <= 16000.0 => 1.2,
            _ => 0.75,
        };
        println!("{fc:7} Hz: diffuse after EQ {d:+.2} dB (bound ±{bound})");
        if d.abs() > bound {
            fails.push(format!("{fc} Hz: {d:+.2} > ±{bound}"));
        }
    }
    assert!(fails.is_empty(), "{fails:#?}");
}
