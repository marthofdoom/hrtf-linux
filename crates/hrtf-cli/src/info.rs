//! `hrtfctl info`: what setup did to the HRIR set (resample, lead trim, DF EQ), the
//! diffuse-field and frontal magnitude responses before/after EQ (1/3-octave bands),
//! and the per-layout calibration gains.

use crate::args::Args;
use crate::CliError;
use hrtf_core::eq::solid_angle_weights;
use hrtf_core::{prepare_personal, Layout, RenderConfig, Renderer};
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
    if n == 0 {
        // Band narrower than a bin: nearest bin.
        let k = ((fc / df).round() as usize).min(p.len() - 1);
        return 10.0 * p[k].max(1e-300).log10();
    }
    10.0 * (s / n as f64).max(1e-300).log10()
}

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let mut flags = vec!["rate", "block", "hrir"];
    flags.extend(Args::PERSONAL_FLAGS);
    let a = Args::parse(argv, &flags)?;
    if !a.positional.is_empty() {
        return Err(CliError::Usage("info takes no positional arguments".into()));
    }
    let rate = a.num::<f64>("rate")?.unwrap_or(48000.0);
    let block = a.block()?.unwrap_or(128);
    let path = a.hrir_path();
    let personal = a.personal()?;
    let hrtf =
        prepare_personal(&path, rate, &personal).map_err(|e| format!("{}: {e}", path.display()))?;
    let set = &hrtf.set;
    let rep = &hrtf.report;
    println!("hrir: {} ({} measurements)", set.name, set.len());
    println!(
        "resample: {} -> {} Hz, {} -> {} taps, worst spill {:.1} dB",
        rep.resample.from_rate,
        rep.resample.to_rate,
        rep.resample.from_len,
        rep.resample.to_len,
        rep.resample.worst_spill_db
    );
    let t = &rep.trim;
    println!(
        "lead trim: common lead {} samples (louder-ear ref, -60 dB) -> dropped {} (guard {}), {:.3} ms; \
         worst dropped {:.1} dB re louder ear, {:.1} dB re own IR; strict per-IR lead would be {}",
        t.lead_pair, t.dropped, t.guard, t.ms, t.worst_pair_db, t.worst_ir_db, t.lead_strict
    );
    println!(
        "DF EQ: min-phase FIR {} taps ({:.1} ms), tail cut {:.1} dB; LF ref (200-400 Hz) of measured DF {:.2} dB",
        rep.eq_len,
        rep.eq_len as f64 / rate * 1e3,
        rep.eq_tail_db,
        hrtf.curve.ref_db()
    );
    println!("HRIR length after trim: {} taps", set.ir_len());
    println!(
        "personal ([render] keys; D-160..D-166):\n  {}",
        personal.to_string().trim_end().replace('\n', "\n  ")
    );
    println!("{}", crate::render::pinna_line(&rep.pinna));
    println!("{}", crate::render::itd_line(&rep.itd));

    // Responses on a fine grid at the graph rate.
    let nf = (rate as usize).next_power_of_two() * 2;
    let df = rate / nf as f64;
    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(nf);
    let mut tbuf = fft.make_input_vec();
    let mut cbuf = fft.make_output_vec();
    let mut spec = |x: &[f64]| -> Vec<f64> {
        tbuf.fill(0.0);
        tbuf[..x.len()].copy_from_slice(x);
        fft.process(&mut tbuf, &mut cbuf).expect("fft length");
        cbuf.iter().map(|c| c.norm_sqr()).collect()
    };
    let g2 = spec(&hrtf.eq_fir);
    let w = solid_angle_weights(set.positions());
    let mut dfp = vec![0.0f64; nf / 2 + 1];
    for (m, wm) in w.iter().enumerate() {
        for ear in 0..2 {
            for (a, v) in dfp.iter_mut().zip(spec(set.ir(m, ear))) {
                *a += 0.5 * wm * v;
            }
        }
    }
    let f0 = set.nearest(0.0, 0.0);
    let fr: Vec<f64> = spec(set.ir(f0, 0))
        .iter()
        .zip(spec(set.ir(f0, 1)))
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    let mul = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).collect::<Vec<_>>();
    let df_after = mul(&dfp, &g2);
    let fr_after = mul(&fr, &g2);
    let r = hrtf.curve.ref_db();
    println!("\n1/3-octave band power, dB. 'before' re the measured DF's LF reference ({r:.2} dB); 'after' absolute (EQ target: diffuse 0 dB)\n");
    println!("| f Hz | diffuse before | diffuse after | frontal before | frontal after | EQ dB |");
    println!("|---|---|---|---|---|---|");
    for &fc in CENTRES.iter().filter(|&&f| f < rate / 2.0) {
        println!(
            "| {fc} | {:+.2} | {:+.2} | {:+.2} | {:+.2} | {:+.2} |",
            band_db(&dfp, df, fc) - r,
            band_db(&df_after, df, fc),
            band_db(&fr, df, fc) - r,
            band_db(&fr_after, df, fc),
            band_db(&g2, df, fc)
        );
    }

    println!("\ncalibration (block {block}):");
    for (name, layout, upmix) in [
        ("mono", Layout::Mono, false),
        ("stereo", Layout::Stereo, false),
        ("5.1", Layout::Surround51, false),
        ("7.1", Layout::Surround71, false),
        ("stereo upmix", Layout::Stereo, true),
    ] {
        let rr = Renderer::new(&hrtf, rate, RenderConfig::new(layout, upmix, block))
            .map_err(|e| e.to_string())?;
        let i = rr.info();
        let gains: Vec<String> = i
            .sources
            .iter()
            .filter(|s| {
                !s.label.starts_with("grid")
                    || s.label.ends_with(" 0°")
                    || s.label.contains("@ 90°")
                    || s.label.contains("@ -90°")
            })
            .map(|s| format!("{} {:+.2} dB", s.label, 20.0 * s.gain.log10()))
            .collect();
        println!(
            "  {name}: HRIR partitions {}, EQ partitions {}{}{}",
            i.hrir_partitions,
            i.eq_partitions,
            i.lf_delay
                .map_or(String::new(), |d| format!(", LF split delay {d}")),
            if gains.is_empty() {
                String::new()
            } else {
                format!("; {}", gains.join(", "))
            }
        );
    }
    Ok(true)
}
