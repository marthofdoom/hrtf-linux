//! Partitioned convolution vs naive direct-form f64 reference, same (resampled,
//! lead-trimmed) full-length KEMAR IRs, all 7 directional 7.1 speakers at once; and the
//! whole fixed-layout Renderer path (calibrated HRIRs + DF EQ FIR) vs an exact f64
//! reference.
mod common;
use common::*;
use hrtf_core::conv::{direct_convolve, Convolver};
use hrtf_core::layout::{resolve, Layout};

fn sweep(n: usize, amp: f32) -> Vec<f32> {
    // Exponential sine sweep 20 Hz -> 20 kHz.
    let (f0, f1) = (20.0f64, 20000.0f64);
    let t = n as f64 / FS;
    let k = (f1 / f0).ln();
    (0..n)
        .map(|i| {
            let ti = i as f64 / FS;
            let ph = 2.0 * std::f64::consts::PI * f0 * t / k * ((ti / t * k).exp() - 1.0);
            (ph.sin() as f32) * amp
        })
        .collect()
}

#[test]
fn partitioned_matches_direct_form() {
    let set = &kemar().set;
    let spk = resolve(Layout::Surround71, set);
    let irs: Vec<[&[f64]; 2]> = spk
        .iter()
        .map(|s| [set.ir(s.measurement, 0), set.ir(s.measurement, 1)])
        .collect();
    let n = 8192;
    for &b in &[64usize, 128, 256] {
        for kind in ["noise", "sweep"] {
            let inputs: Vec<Vec<f32>> = (0..irs.len())
                .map(|s| match kind {
                    "noise" => noise(n, 17 + s as u64, 0.5),
                    _ => {
                        let mut x = sweep(n, 0.5);
                        x.rotate_right(s * 311); // decorrelate the sources
                        x
                    }
                })
                .collect();
            let mut conv = Convolver::new(b, &irs, &vec![1.0; irs.len()]).unwrap();
            let mut ol = vec![0.0f32; n];
            let mut or = vec![0.0f32; n];
            for k in 0..n / b {
                let refs: Vec<&[f32]> = inputs.iter().map(|x| &x[k * b..(k + 1) * b]).collect();
                conv.process(
                    &refs,
                    &mut ol[k * b..(k + 1) * b],
                    &mut or[k * b..(k + 1) * b],
                );
            }
            let mut rl = vec![0.0f64; n];
            let mut rr = vec![0.0f64; n];
            for (x, ir) in inputs.iter().zip(&irs) {
                direct_convolve(x, ir[0], &mut rl);
                direct_convolve(x, ir[1], &mut rr);
            }
            let mut peak = 0.0f64;
            let mut sq = 0.0f64;
            let mut ref_peak = 0.0f64;
            for (y, r) in ol.iter().zip(&rl).chain(or.iter().zip(&rr)) {
                let e = *y as f64 - r;
                peak = peak.max(e.abs());
                sq += e * e;
                ref_peak = ref_peak.max(r.abs());
            }
            let rms = (sq / (2 * n) as f64).sqrt();
            // Inputs at -6 dBFS on all 7 channels drive the output well above 0 dBFS;
            // f32 output samples there cannot even be represented to -120 dBFS. So the
            // gate is the residual relative to the output peak, which equals the dBFS
            // residual of a full-scale (0 dBFS peak) output.
            let rel = db(peak) - db(ref_peak);
            println!(
                "B={b} {kind}: residual peak {:.1} dBFS, rms {:.1} dBFS, output peak {:.1} dBFS \
                 -> residual {rel:.1} dB re output peak",
                db(peak),
                db(rms),
                db(ref_peak)
            );
            assert!(rel < -120.0, "B={b} {kind}: residual {rel:.1} dB re peak");
        }
    }
}

/// Whole 7.1 renderer (7 calibrated HRIR pairs, then the shared DF EQ FIR, LFE silent)
/// vs exact f64 convolution with gain * HRIR * EQ. Gate -115 dB re peak (D-022):
/// measured -119.6 / -123.8 / -123.3 dB at B = 64/128/256, limited below 100 Hz by f32
/// partition cancellation of the EQ's +31 dB LF correction (per-band SNR >= 114 dB).
#[test]
fn renderer_fixed_path_matches_reference() {
    use hrtf_core::Renderer;
    let h = kemar();
    let n = 16384;
    for &b in &[64usize, 128, 256] {
        let cfg = hrtf_core::RenderConfig::new(Layout::Surround71, false, b);
        let mut r = Renderer::new(h, FS, cfg).unwrap();
        let spk = resolve(Layout::Surround71, &h.set);
        let mut inputs = vec![vec![0.0f32; n]; 8];
        for (i, s) in spk.iter().enumerate() {
            inputs[s.channel] = noise(n, 31 + i as u64, 0.5);
        }
        let (ol, or) = run(&mut r, &inputs);
        let mut worst = f64::NEG_INFINITY;
        for (ear, y) in [&ol, &or].into_iter().enumerate() {
            let mut want = vec![0.0f64; n];
            for (s, si) in spk.iter().zip(&r.info().sources) {
                conv_add(
                    &inputs[s.channel],
                    &composite(s.measurement, ear, si.gain),
                    &mut want,
                );
            }
            let e = y
                .iter()
                .zip(&want)
                .fold(0.0f64, |a, (v, w)| a.max((*v as f64 - w).abs()));
            worst = worst.max(db(e) - db(peak(&want)));
        }
        println!("renderer 7.1 B={b}: residual {worst:.1} dB re output peak");
        // New whole-path gate (D-022): -115 dB re peak. The core convolver keeps -120.
        assert!(worst < -115.0, "B={b}: residual {worst:.1} dB re peak");
    }
}
