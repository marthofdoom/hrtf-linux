//! `hrtfctl bench`: per-block timing of the renderer across configurations.

use crate::args::Args;
use crate::signal::noise;
use crate::CliError;
use hrtf_core::conv::Convolver;
use hrtf_core::{prepare_personal, AutoParams, AutoRenderer, Layout, RenderConfig, Renderer};
use std::time::Instant;

const FS: f64 = 48000.0;
const WARMUP_BLOCKS: usize = 200;
const MIN_BLOCKS: usize = 2000;
const INPUT_SECONDS: usize = 2;
const GATE_PCT: f64 = 3.0;

/// How to produce the benchmark input for a config.
#[derive(Clone, Copy)]
enum Input {
    /// Independent noise per channel.
    Independent,
    /// One noise source, constant-power panned slowly L -> R (stereo only).
    PanSweep,
    /// Independent noise scaled into the f32 subnormal range (L1).
    Denormal,
    /// One noise source, right channel delayed 12 samples and -3 dB (an ITD/ILD-bearing
    /// source: the upmix v2 classifier keeps it, so the keep path is active; stereo only).
    TimeOffset,
}

struct Row {
    name: String,
    block: usize,
    mean: f64,
    p99: f64,
    max: f64,
}

/// Anything that processes one block of `inputs` into `l`/`r`.
trait Proc {
    fn run(&mut self, inputs: &[&[f32]], l: &mut [f32], r: &mut [f32]);
}
impl Proc for Renderer {
    fn run(&mut self, i: &[&[f32]], l: &mut [f32], r: &mut [f32]) {
        self.process(i, l, r);
    }
}
impl Proc for AutoRenderer {
    fn run(&mut self, i: &[&[f32]], l: &mut [f32], r: &mut [f32]) {
        self.process(i, l, r);
    }
}
impl Proc for Convolver {
    fn run(&mut self, i: &[&[f32]], l: &mut [f32], r: &mut [f32]) {
        self.process(i, l, r);
    }
}

/// Pre-generate `channels` input signals of 2 s (a multiple of every block size).
fn gen_input(channels: usize, kind: Input) -> Vec<Vec<f32>> {
    let n = INPUT_SECONDS * FS as usize;
    match kind {
        Input::Independent => (0..channels)
            .map(|c| noise(n, 101 + c as u64, 0.5))
            .collect(),
        Input::Denormal => (0..channels)
            .map(|c| noise(n, 101 + c as u64, 1.0e-39))
            .collect(),
        Input::PanSweep => {
            let x = noise(n, 555, 0.5);
            let pan = |g: fn(f64) -> f64| -> Vec<f32> {
                x.iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let th = (i as f64 / n as f64) * std::f64::consts::FRAC_PI_2;
                        *v * g(th) as f32
                    })
                    .collect()
            };
            vec![pan(f64::cos), pan(f64::sin)]
        }
        Input::TimeOffset => {
            let x = noise(n + 12, 556, 0.5);
            vec![
                x[12..].to_vec(),
                x[..n]
                    .iter()
                    .map(|v| v * std::f32::consts::FRAC_1_SQRT_2)
                    .collect(),
            ]
        }
    }
}

/// Time `p` block by block; returns (mean, p99, max) in ns per block.
fn time_it<P: Proc>(p: &mut P, block: usize, input: &[Vec<f32>], secs: f64) -> (f64, f64, f64) {
    let nblk_in = input[0].len() / block;
    let total = (((secs * FS) as usize) / block).max(MIN_BLOCKS);
    let mut l = vec![0.0f32; block];
    let mut r = vec![0.0f32; block];
    let mut refs: Vec<&[f32]> = Vec::with_capacity(input.len());
    let mut times = vec![0u64; total];
    for k in 0..WARMUP_BLOCKS + total {
        let kk = k % nblk_in;
        refs.clear();
        refs.extend(input.iter().map(|x| &x[kk * block..(kk + 1) * block]));
        let t0 = Instant::now();
        p.run(&refs, &mut l, &mut r);
        let dt = t0.elapsed().as_nanos() as u64;
        std::hint::black_box((&l, &r));
        if k >= WARMUP_BLOCKS {
            times[k - WARMUP_BLOCKS] = dt;
        }
    }
    times.sort_unstable();
    let mean = times.iter().map(|&t| t as f64).sum::<f64>() / total as f64;
    let p99 = times[((total as f64 * 0.99) as usize).min(total - 1)] as f64;
    (mean, p99, times[total - 1] as f64)
}

fn cpu_model() -> Option<String> {
    let s = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    s.lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_string())
}

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(
        argv,
        &[
            "block",
            "seconds",
            "upmix-synth",
            "hrir",
            "room",
            "headphone",
            "room-param",
            "pinna-strength",
            "pinna-smooth-oct",
            "pinna-freq-scale",
            "itd-scale",
        ],
    )?;
    let personal = a.personal()?;
    // Optional room model on every config (D-110), for CPU A/B against `--room off`.
    let (room_preset, room) = crate::render::room_from_args(&a)?;
    let synth = crate::render::upmix_synth_arg(&a)?;
    let cfg = |layout, upmix, b| {
        let mut c = RenderConfig::new(layout, upmix, b);
        c.room = room;
        c.upmix_params.synth = synth;
        c
    };
    if !a.positional.is_empty() {
        return Err(CliError::Usage(
            "bench takes no positional arguments".into(),
        ));
    }
    let blocks: Vec<usize> = match a.block()? {
        Some(b) => vec![b],
        None => vec![64, 128, 256],
    };
    let secs = a.seconds()?.unwrap_or(10.0);
    let path = a.hrir_path();
    let hrtf =
        prepare_personal(&path, FS, &personal).map_err(|e| format!("{}: {e}", path.display()))?;
    let set = &hrtf.set;

    if cfg!(debug_assertions) {
        println!("WARNING: DEBUG BUILD - these numbers are meaningless; rebuild with --release");
    }
    println!(
        "cpu: {}",
        cpu_model().unwrap_or_else(|| "unknown (/proc/cpuinfo unreadable)".into())
    );
    println!(
        "target feature avx2 enabled at compile time: {}",
        cfg!(target_feature = "avx2")
    );
    println!("hrir: {}, ir_len {}, {FS} Hz", set.name, set.ir_len());
    println!("room: {}", room_preset.name());
    println!("{}", crate::render::pinna_line(&hrtf.report.pinna));
    println!("{}\n", crate::render::itd_line(&hrtf.report.itd));

    let configs: [(&str, Layout, bool, Input); 9] = [
        ("mono", Layout::Mono, false, Input::Independent),
        (
            "stereo (upmix off)",
            Layout::Stereo,
            false,
            Input::Independent,
        ),
        (
            "stereo upmix (independent L/R noise)",
            Layout::Stereo,
            true,
            Input::Independent,
        ),
        (
            "stereo upmix (panned single source)",
            Layout::Stereo,
            true,
            Input::PanSweep,
        ),
        (
            "stereo upmix (time-offset source, v2 keep path)",
            Layout::Stereo,
            true,
            Input::TimeOffset,
        ),
        ("5.1", Layout::Surround51, false, Input::Independent),
        ("7.1", Layout::Surround71, false, Input::Independent),
        (
            "7.1 subnormal input, no FTZ/DAZ",
            Layout::Surround71,
            false,
            Input::Denormal,
        ),
        (
            "stereo upmix subnormal input, no FTZ/DAZ",
            Layout::Stereo,
            true,
            Input::Denormal,
        ),
    ];

    let mut rows: Vec<Row> = Vec::new();
    for &b in &blocks {
        for (name, layout, upmix, kind) in &configs {
            let input = gen_input(layout.channels(), *kind);
            let mut r =
                Renderer::new(&hrtf, FS, cfg(*layout, *upmix, b)).map_err(|e| e.to_string())?;
            let (mean, p99, max) = time_it(&mut r, b, &input, secs);
            if r.fault() {
                return Err(format!("renderer fault in config '{name}' B={b}").into());
            }
            rows.push(Row {
                name: name.to_string(),
                block: b,
                mean,
                p99,
                max,
            });
        }
        // Same subnormal inputs with the documented RT init (hrtf_core::rt).
        for (name, layout, upmix) in [
            ("7.1 subnormal input, FTZ/DAZ on", Layout::Surround71, false),
            (
                "stereo upmix subnormal input, FTZ/DAZ on",
                Layout::Stereo,
                true,
            ),
        ] {
            let input = gen_input(layout.channels(), Input::Denormal);
            let mut r =
                Renderer::new(&hrtf, FS, cfg(layout, upmix, b)).map_err(|e| e.to_string())?;
            let st = hrtf_core::rt::enable_ftz_daz();
            let (mean, p99, max) = time_it(&mut r, b, &input, secs);
            hrtf_core::rt::restore(st);
            rows.push(Row {
                name: name.to_string(),
                block: b,
                mean,
                p99,
                max,
            });
        }
        // layout = "auto" (D-250): 8 inputs, content detected. `n` = channels carrying
        // noise (2 = stereo content, 6 = 5.1, 8 = 7.1); `hold` = both crossfades held
        // half way: stereo engine + all 12 fixed sources (the transition worst case, which
        // really lasts 40 ms plus the tails).
        for (name, n, hold) in [
            ("auto: stereo content (independent L/R noise)", 2, false),
            ("auto: 5.1 content", 6, false),
            ("auto: 7.1 content", 8, false),
            (
                "auto: transition worst case (held crossfade, 7.1 noise)",
                8,
                true,
            ),
        ] {
            let mut input = gen_input(8, Input::Independent);
            for ch in input.iter_mut().skip(n) {
                ch.fill(0.0);
            }
            let mut r = AutoRenderer::new(
                &hrtf,
                FS,
                cfg(Layout::Stereo, true, b),
                AutoParams::default(),
            )
            .map_err(|e| e.to_string())?;
            r.hold_crossfade(hold);
            let (mean, p99, max) = time_it(&mut r, b, &input, secs);
            if r.fault() {
                return Err(format!("renderer fault in config '{name}' B={b}").into());
            }
            rows.push(Row {
                name: name.to_string(),
                block: b,
                mean,
                p99,
                max,
            });
        }
        // Upmix MAC-load bound: 39 sources, every grid FDL full.
        let m = set.nearest(0.0, 0.0);
        let ir = [set.ir(m, 0), set.ir(m, 1)];
        let irs = vec![ir; 39];
        // (HRTF stage only; the renderer adds the per-ear DF EQ stage on top.)
        let mut c = Convolver::new(b, &irs, &vec![0.1; 39]).map_err(|e| e.to_string())?;
        let input = gen_input(39, Input::Independent);
        let (mean, p99, max) = time_it(&mut c, b, &input, secs);
        rows.push(Row {
            name: "upmix worst-case bound (39-src conv)".into(),
            block: b,
            mean,
            p99,
            max,
        });
    }

    println!("| config | block | mean ns/block | p99 ns/block | max ns/block | mean % of one core | p99 % of one core |");
    println!("|---|---|---|---|---|---|---|");
    for r in &rows {
        let budget = r.block as f64 / FS * 1e9;
        println!(
            "| {} | {} | {:.0} | {:.0} | {:.0} | {:.2} | {:.2} |",
            r.name,
            r.block,
            r.mean,
            r.p99,
            r.max,
            r.mean / budget * 100.0,
            r.p99 / budget * 100.0
        );
    }

    let gate_row = rows.iter().find(|r| r.name == "7.1" && r.block == 256);
    match gate_row {
        Some(r) => {
            let pct = r.mean / (256.0 / FS * 1e9) * 100.0;
            println!(
                "\ngate: 7.1 @ B=256 mean < {GATE_PCT}% of one core: {} ({pct:.2}%)",
                if pct < GATE_PCT { "PASS" } else { "FAIL" }
            );
            Ok(pct < GATE_PCT)
        }
        None => {
            println!("\ngate: 7.1 @ B=256 not measured (use default blocks)");
            Ok(true)
        }
    }
}
