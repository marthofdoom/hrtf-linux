//! `hrtfctl levels`: per-ear level of every layout x test signal vs plain playback
//! (D-016/D-018). Uses `hrtf_core::levels` (periodic signals, steady-state power).

use crate::args::Args;
use crate::CliError;
use hrtf_core::levels::{level_table, period_for};
use hrtf_core::prepare;

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let a = Args::parse(argv, &["rate", "block", "hrir"])?;
    if !a.positional.is_empty() {
        return Err(CliError::Usage(
            "levels takes no positional arguments".into(),
        ));
    }
    let rate = a.num::<f64>("rate")?.unwrap_or(48000.0);
    let block = a.block()?.unwrap_or(128);
    let path = a.hrir_path();
    let hrtf = prepare(&path, rate).map_err(|e| format!("{}: {e}", path.display()))?;
    let rows = level_table(&hrtf, block)?;
    println!(
        "level vs plain playback, per ear (dB), {rate} Hz, block {block}, period {}\n",
        period_for(rate)
    );
    println!("| config | signal | left dB | right dB |");
    println!("|---|---|---|---|");
    for r in &rows {
        println!(
            "| {} | {} | {:+.2} | {:+.2} |",
            r.config, r.signal, r.db[0], r.db[1]
        );
    }
    println!("\n| config | worst |dev| broadband (white, pink) | worst |dev| any signal |");
    println!("|---|---|---|");
    let mut cfgs: Vec<&str> = rows.iter().map(|r| r.config.as_str()).collect();
    cfgs.dedup();
    for c in cfgs {
        let worst = |pred: &dyn Fn(&str) -> bool| {
            rows.iter()
                .filter(|r| r.config == c && pred(&r.signal))
                .flat_map(|r| r.db)
                .fold(0.0f64, |m, v| m.max(v.abs()))
        };
        println!(
            "| {c} | {:.2} | {:.2} |",
            worst(&|s| s == "white" || s == "pink"),
            worst(&|_| true)
        );
    }
    Ok(true)
}
