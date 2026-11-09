//! `hrtfctl nulltest`: partitioned FFT convolver vs naive f64 direct form, all 7
//! directional speakers of 7.1. Mirrors crates/hrtf-core/tests/null.rs.

use crate::args::{db, Args};
use crate::signal::{noise, sweep};
use crate::CliError;
use hrtf_core::conv::{direct_convolve, Convolver};
use hrtf_core::layout::resolve;
use hrtf_core::{prepare, Layout};

const FS: f64 = 48000.0;
const GATE_DB: f64 = -120.0;

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, &["block", "seconds", "hrir"])?;
    if !a.positional.is_empty() {
        return Err(CliError::Usage(
            "nulltest takes no positional arguments".into(),
        ));
    }
    let blocks: Vec<usize> = match a.block()? {
        Some(b) => vec![b],
        None => vec![64, 128, 256],
    };
    let secs = a.seconds()?.unwrap_or(1.0);
    let path = a.hrir_path();
    let hrtf = prepare(&path, FS).map_err(|e| format!("{}: {e}", path.display()))?;
    let set = &hrtf.set;

    let spk = resolve(Layout::Surround71, set);
    let irs: Vec<[&[f64]; 2]> = spk
        .iter()
        .map(|s| [set.ir(s.measurement, 0), set.ir(s.measurement, 1)])
        .collect();
    let gains = vec![1.0; irs.len()];

    println!("| block | signal | residual peak dBFS | residual rms dBFS | output peak dBFS | residual re peak dB | result |");
    println!("|---|---|---|---|---|---|---|");
    let mut all_pass = true;
    for &b in &blocks {
        // Whole number of blocks, at least one.
        let n = (((secs * FS) as usize) / b).max(1) * b;
        for kind in ["noise", "sweep"] {
            let inputs: Vec<Vec<f32>> = (0..irs.len())
                .map(|s| match kind {
                    "noise" => noise(n, 17 + s as u64, 0.5),
                    _ => {
                        let mut x = sweep(n, FS, 0.5);
                        x.rotate_right((s * 311) % n);
                        x
                    }
                })
                .collect();
            let mut conv = Convolver::new(b, &irs, &gains).map_err(|e| e.to_string())?;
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
            if conv.fault() {
                return Err("convolver reported a fault".to_string().into());
            }
            let mut rl = vec![0.0f64; n];
            let mut rr = vec![0.0f64; n];
            for (x, ir) in inputs.iter().zip(&irs) {
                direct_convolve(x, ir[0], &mut rl);
                direct_convolve(x, ir[1], &mut rr);
            }
            let (mut peak, mut sq, mut ref_peak) = (0.0f64, 0.0f64, 0.0f64);
            for (y, r) in ol.iter().zip(&rl).chain(or.iter().zip(&rr)) {
                let e = *y as f64 - r;
                peak = peak.max(e.abs());
                sq += e * e;
                ref_peak = ref_peak.max(r.abs());
            }
            let rms = (sq / (2 * n) as f64).sqrt();
            // Gate is relative to the reference output peak (== dBFS residual of a
            // 0 dBFS-peak output); the summed output itself exceeds 0 dBFS.
            let rel = db(peak) - db(ref_peak);
            let pass = rel < GATE_DB;
            all_pass &= pass;
            println!(
                "| {b} | {kind} | {:.1} | {:.1} | {:.1} | {rel:.1} | {} |",
                db(peak),
                db(rms),
                db(ref_peak),
                if pass { "PASS" } else { "FAIL" }
            );
        }
    }
    println!("\ngate: residual < {GATE_DB} dB re output peak, {secs} s at {FS} Hz, 7 sources");
    Ok(all_pass)
}
