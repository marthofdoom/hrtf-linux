//! hrtfctl: offline file-in/file-out renderer, null test and performance benchmark
//! for hrtf-core. Arg parsing is hand-rolled (no extra dependencies).

mod args;
mod bench;
mod ctl;
mod fit;
mod info;
mod json;
mod levels;
mod nulltest;
mod render;
mod routing;
mod run;
mod signal;

use std::process::ExitCode;

const USAGE: &str = "\
hrtfctl - offline tooling for hrtf-linux

USAGE:
  hrtfctl render --layout mono|stereo|5.1|7.1|auto [--upmix on|off] [--block N]
                 [--upmix-mode auto|relocate|passthrough] [--upmix-synth xfade|bin|bank]
                 [--pan-center C]
                 [--hrir PATH] [--lfe-gain-db X] [--lf-crossover-hz F]
                 [--room off|light|medium|custom] [--headphone none|open|closed]
                 [--room-param k=v,...] [--pinna-strength S] [--pinna-smooth-oct O]
                 [--pinna-freq-scale F] [--itd-scale S] in.wav out.wav
      Render a WAV (f32 / 16-bit / 24-bit PCM) to binaural stereo (f32 WAV).
      Defaults: --upmix on, --upmix-mode auto (D-035), --upmix-synth xfade (D-200: per-bin gains
      crossfaded on consistent frames + junction match; bin = the pre-D-200 synthesis; bank = opt-in
      time-domain synthesis, ~1.85x CPU, weaker on mixtures), --block 128, --lfe-gain-db -6, --lf-crossover-hz 250
      (stereo LF direct path; 0 = off), bundled KEMAR HRIR. Any integral rate.
      Room (D-102/D-110, OPTIONAL, default off): early reflections + short tail on the HRTF branch only;
      --headphone picks light (open) / medium (closed) when --room is absent; presets UNTUNED.
      --room-param keys: amount_db er_first_ms er_last_ms er_pairs decay_ms tail_ms tail_pulses
      tail_db spread_ms shadow_db damping_hz.
      --pinna-strength S in 0..1 (default 1 = measured HRTF): scales the fine pinna detail above
      ~2.5-5 kHz at load (D-130); --pinna-smooth-oct O in 0.1..3 (default 1.5) = envelope width.
      --pinna-freq-scale F in 0.8..1.25 (default 1): moves the pinna notches/peaks by F (pinna size,
      >1 = smaller pinna; D-163). --itd-scale S in 0.7..1.3 (default 1): scales the interaural
      time difference (head size, >1 = larger head; D-160). Same keys in hrtf.toml [render].
      --pan-center C in 0.25..1 (default 0.5, D-240): how far a MILD stereo level pan is placed
      off centre (azimuth per dB near the centre = C x 6.6 deg; hard pans always reach +-90);
      1 = the pre-D-240 law (azimuth linear in the pan angle).
  hrtfctl nulltest [--block N] [--seconds S] [--hrir PATH]
      Partitioned convolver vs naive f64 reference (gate < -120 dB re peak).
  hrtfctl bench [--block N] [--seconds S] [--hrir PATH] [--room off|light|medium]
                [--pinna-strength S] [--pinna-smooth-oct O] [--pinna-freq-scale F]
                [--itd-scale S] [--upmix-synth xfade|bin|bank]
      Per-block timing of the renderer (build with --release!).
  hrtfctl levels [--rate R] [--block N] [--hrir PATH]
      Per-ear level of every layout x test signal vs plain playback (D-018).
  hrtfctl info [--rate R] [--block N] [--hrir PATH] [--pinna-strength S] [--pinna-smooth-oct O]
               [--pinna-freq-scale F] [--itd-scale S]
      Setup report: resample, lead trim, DF EQ, personal knobs, 1/3-oct responses, calibration gains.
  hrtfctl fit [--no-save] [--answers 1,2,s,...] [--config PATH] [--aspects LIST] [--hrir PATH]
  hrtfctl fit --reset [--config PATH]
      Interactive calibration for the headphones you wear (D-101, D-167): 4 aspects (itd_scale,
      pinna_freq_scale, pinna_strength, upmix_synth), about 10 short A/B trials, a few minutes.
      Plays on the current default sink with pw-cat; nothing is changed until you confirm the
      final 'Save these settings?' (the config is backed up first; only the fitted [render] keys
      are written). --no-save never writes the config. --answers scripts the replies (tests,
      may end with y to confirm the save). --reset restores the defaults after a backup.
  hrtfctl on|off|toggle [--name N] [--unit U]
      on: remember the default sink, start the hrtf-linux user service, wait for the node
      (<= 5 s), make it the default sink. off: restore the remembered default sink, then
      stop the service. toggle: off if the service is active, else on.
      Defaults: --name hrtf.sink, --unit hrtf-linux.service.
  hrtfctl status [--json] [--name N] [--unit U]
      Service / default sink / node status. Exit 0 only if the service is active, the node
      is reachable and not fatal; otherwise 1.
  hrtfctl bypass on|off|toggle [--name N]
      Switch the node's bypass over its control socket.
  hrtfctl routing print [--config PATH]
      Render [routing] of hrtf.toml as the WirePlumber snippet for wireplumber/scripts/hrtf-routing.lua
      (default config: ~/.config/hrtf-linux/hrtf.toml).
  hrtfctl run [--profile NAME] [--name N] [--latency default|low] [--no-inherit-lease] [--no-env] [--] [NAME=value...] <command> [args...]
      Per-launch enable (Steam launch option `hrtfctl run -- %command%`). NAME=value words right
      after `--` are environment for the command, like `env` (stops at the first other word; only
      the names are logged). Starts the node
      if none runs (it stops itself when idle), holds a lease on it while <command> runs,
      runs <command> with PIPEWIRE_NODE=PULSE_SINK=hrtf.sink and exits with its status. The command
      inherits the lease socket (the node stays up while any descendant lives).
      The default sink is never changed. Env: HRTF_LINUX_OFF=1 (plain run, no hrtf),
      HRTF_LINUX_PROFILE, HRTF_LINUX_NAME. If the node cannot be started the command runs
      WITHOUT hrtf (loud warning). Diagnostics: always logs to $XDG_STATE_HOME/hrtf-linux/run.log;
      --no-inherit-lease / HRTF_LINUX_NO_INHERIT=1 keeps the lease fd out of the command (the
      wrapper holds it; safe for containers); --no-env / HRTF_LINUX_NO_ENV=1 does not set the
      PIPEWIRE_NODE/PULSE_SINK hint.
      --latency low / HRTF_LINUX_LATENCY=low sets PULSE_PROP='pulse.min.req=48/48000' for the
      command (appended to any PULSE_PROP you have): Wine/Proton then buffers 10 ms periods
      instead of 26.7 ms. Independent of the node; applies on every path, also with --no-env.
      A user `PULSE_PROP=...` word replaces ours entirely (the last assignment wins). Like all
      child env, PULSE_PROP reaches the WHOLE descendant process tree (e.g. Mod Organizer 2,
      launchers, CEF/web helpers), so every pulse client in the tree gets pulse.min.req=48/48000.
      An invalid HRTF_LINUX_LATENCY value only warns (stderr + run.log) and uses default; the
      values are case-insensitive. An invalid --latency value is a usage error.
  hrtfctl help
";

/// Failure kinds: usage errors exit 2, runtime errors exit 1.
#[derive(Debug)]
pub enum CliError {
    Usage(String),
    Fail(String),
}

impl From<String> for CliError {
    fn from(s: String) -> Self {
        CliError::Fail(s)
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = argv.split_first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    if cmd == "run" {
        return match run::run(rest) {
            Ok(code) => ExitCode::from(code),
            Err(CliError::Usage(m)) => {
                eprintln!("hrtfctl: {m}\n");
                eprint!("{USAGE}");
                ExitCode::from(2)
            }
            Err(CliError::Fail(m)) => {
                eprintln!("hrtfctl: error: {m}");
                ExitCode::from(1)
            }
        };
    }
    let res = match cmd.as_str() {
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        "render" => render::run(rest),
        "nulltest" => nulltest::run(rest),
        "bench" => bench::run(rest),
        "levels" => levels::run(rest),
        "info" => info::run(rest),
        "fit" => fit::run(rest),
        "on" => ctl::run_on(rest),
        "off" => ctl::run_off(rest),
        "toggle" => ctl::run_toggle(rest),
        "status" => ctl::run_status(rest),
        "bypass" => ctl::run_bypass(rest),
        "routing" => routing::run(rest),
        other => Err(CliError::Usage(format!("unknown subcommand '{other}'"))),
    };
    match res {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(CliError::Usage(m)) => {
            eprintln!("hrtfctl: {m}\n");
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
        Err(CliError::Fail(m)) => {
            eprintln!("hrtfctl: error: {m}");
            ExitCode::from(1)
        }
    }
}
