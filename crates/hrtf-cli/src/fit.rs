//! `hrtfctl fit`: optometry-style calibration (D-101, D-167, docs/DESIGN-personalise.md).
//!
//! One aspect at a time: extremes first (A/B), then at most two follow-ups, then the next
//! aspect. Stimuli are rendered in-process through the normal `Renderer` path (same as
//! `hrtfctl render`), level-matched per pair, written as temp WAVs under
//! `$XDG_RUNTIME_DIR/hrtf-fit/` and played on the CURRENT default sink with
//! `pw-cat --playback` (no target or volume changes). Nothing is written except the temp
//! dir, `$XDG_STATE_HOME/hrtf-linux/fit-result.json` and, only after an explicit `y`,
//! `~/.config/hrtf-linux/hrtf.toml` (backed up first; only the fitted `[render]` keys).

use crate::args::Args;
use crate::{json, CliError};
use hrtf_core::{
    HrirSet, Hrtf, Layout, PersonalSettings, RenderConfig, Renderer, UpmixMode, UpmixSynth,
};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

const RATE: u32 = 48_000;
/// Level of every test file (both members of a pair): RMS over both channels, dBFS.
const TARGET_RMS_DB: f64 = -26.0;
/// Peak ceiling of the test files, -3 dBFS (purely for the test files, never the signal path).
const PEAK_LIMIT: f32 = 0.707_945_8;
const GAP_MS: u64 = 700;

// ---------------------------------------------------------------------------------------
// Aspects and the search state machine (pure)
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Aspect {
    ItdScale,
    PinnaFreqScale,
    PinnaStrength,
    UpmixSynth,
}

impl Aspect {
    pub const ALL: [Aspect; 4] = [
        Aspect::ItdScale,
        Aspect::PinnaFreqScale,
        Aspect::PinnaStrength,
        Aspect::UpmixSynth,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Aspect::ItdScale => "itd_scale",
            Aspect::PinnaFreqScale => "pinna_freq_scale",
            Aspect::PinnaStrength => "pinna_strength",
            Aspect::UpmixSynth => "upmix_synth",
        }
    }

    pub fn parse(s: &str) -> Option<Aspect> {
        Aspect::ALL.into_iter().find(|a| a.key() == s)
    }

    /// (low extreme, high extreme, default) of a continuous aspect (D-167); `None` for synth.
    pub fn range(self) -> Option<(f64, f64, f64)> {
        match self {
            Aspect::ItdScale => Some((0.80, 1.20, 1.0)),
            Aspect::PinnaFreqScale => Some((0.88, 1.20, 1.0)),
            Aspect::PinnaStrength => Some((0.30, 1.00, 1.0)),
            Aspect::UpmixSynth => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Aspect::ItdScale => "Width: sounds at the sides",
            Aspect::PinnaFreqScale => "Naturalness: hollow or dull",
            Aspect::PinnaStrength => "Footsteps: muffled or hollow",
            Aspect::UpmixSynth => "Smoothness: crackle or buzz",
        }
    }

    fn question(self) -> &'static str {
        match self {
            Aspect::ItdScale => {
                "Which one puts the sound more clearly OUT at the sides, rather than inside your head?"
            }
            Aspect::PinnaFreqScale => "Which one sounds more natural and less hollow or dull?",
            Aspect::PinnaStrength => "Which footsteps sound more natural (not muffled or hollow)?",
            Aspect::UpmixSynth => "Which one is smoother, with less crackle or buzz?",
        }
    }
}

/// The listener's verdict on a pair (X, Y) as the search sees it (before A/B randomisation).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    X,
    Y,
    Same,
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Extremes,
    Midpoint,
    VsDefault,
    /// Same pair again in the opposite A/B order (a move away from the default must win both).
    VsDefault2,
    Done,
}

/// D-167/D-172 search for a continuous aspect, max 4 trials:
/// T1 low vs high extreme ('same' keeps the default and skips the aspect);
/// T2 winner vs midpoint(winner, default) ('same' prefers the one nearer the default);
/// T3a/T3b best-so-far vs default, played in BOTH A/B orders: the default is replaced only
/// if the same candidate wins both (any 's', default win or disagreement -> default).
/// Exception (D-190): a mild consistent lean. If the candidate won T2 against the point beyond
/// it (so it beat a point on the default's far side as well as the opposite extreme), is at
/// most half the aspect's range from the default, and T3a says 's' (acceptable, not better),
/// the swapped-order T3b decides: 's' or the candidate adopts it, the default keeps the default.
#[derive(Debug)]
pub struct ContSearch {
    lo: f64,
    hi: f64,
    def: f64,
    stage: Stage,
    best: f64,
    cur: Option<(f64, f64)>,
    chosen: f64,
    trials: u32,
    /// The candidate beat the point beyond it in T2 (D-190).
    lean: bool,
    /// T3a said 's' and the lean rule let the confirmation (T3b) proceed.
    soft: bool,
}

impl ContSearch {
    pub fn new(lo: f64, hi: f64, def: f64) -> Self {
        ContSearch {
            lo,
            hi,
            def,
            stage: Stage::Extremes,
            best: def,
            cur: Some((lo, hi)),
            chosen: def,
            trials: 0,
            lean: false,
            soft: false,
        }
    }

    /// The next pair (X, Y) to judge, or `None` when finished.
    pub fn pair(&self) -> Option<(f64, f64)> {
        self.cur
    }

    pub fn chosen(&self) -> f64 {
        self.chosen
    }

    /// The current trial repeats the previous pair and must be shown in the opposite order.
    pub fn reverse_order(&self) -> bool {
        self.stage == Stage::VsDefault2
    }

    pub fn trials(&self) -> u32 {
        self.trials
    }

    #[cfg(test)]
    pub fn done(&self) -> bool {
        self.stage == Stage::Done
    }

    fn finish(&mut self, v: f64) {
        self.chosen = v;
        self.stage = Stage::Done;
        self.cur = None;
    }

    fn go_vs_default(&mut self) {
        if same(self.best, self.def) {
            self.finish(self.def);
        } else {
            self.stage = Stage::VsDefault;
            self.cur = Some((self.best, self.def));
        }
    }

    fn after_extremes(&mut self) {
        if same(self.best, self.def) {
            self.finish(self.def);
            return;
        }
        let mid = r2((self.best + self.def) / 2.0);
        if same(mid, self.best) || same(mid, self.def) {
            self.go_vs_default();
        } else {
            self.stage = Stage::Midpoint;
            self.cur = Some((self.best, mid));
        }
    }

    pub fn answer(&mut self, p: Pick) {
        let Some((x, y)) = self.cur else { return };
        self.trials += 1;
        match self.stage {
            Stage::Extremes => match p {
                Pick::Same => self.finish(self.def),
                Pick::X => {
                    self.best = self.lo;
                    self.after_extremes();
                }
                Pick::Y => {
                    self.best = self.hi;
                    self.after_extremes();
                }
            },
            Stage::Midpoint => {
                // X = winner, Y = midpoint; 'same' keeps the one nearer the default.
                self.best = if p == Pick::X { x } else { y };
                self.lean = p == Pick::Y;
                self.go_vs_default();
            }
            Stage::VsDefault => {
                // X = best so far, Y = default; a clear win is not enough, see T3b.
                let small = (self.best - self.def).abs() <= (self.hi - self.lo) / 2.0 + 1e-9;
                if p == Pick::X {
                    self.stage = Stage::VsDefault2;
                } else if p == Pick::Same && self.lean && small {
                    // D-190: acceptable, not better; the swapped order must not object.
                    self.soft = true;
                    self.stage = Stage::VsDefault2;
                } else {
                    self.finish(y);
                }
            }
            Stage::VsDefault2 => self.finish(if p == Pick::X || (self.soft && p == Pick::Same) {
                x
            } else {
                y
            }),
            Stage::Done => {}
        }
    }
}

/// default synthesis (`xfade` since D-200, was bin) vs bank, up to 2 trials in opposite A/B
/// orders. Pair is (bank, default); bank is chosen only if it wins both (D-172).
#[derive(Debug)]
pub struct SynthSearch {
    chosen: UpmixSynth,
    trials: u32,
    done: bool,
}

impl SynthSearch {
    pub fn new() -> Self {
        SynthSearch {
            chosen: UpmixSynth::default(),
            trials: 0,
            done: false,
        }
    }
    pub fn answer(&mut self, p: Pick) {
        if self.done {
            return;
        }
        self.trials += 1;
        if p != Pick::X {
            self.done = true;
            self.chosen = UpmixSynth::default();
        } else if self.trials >= 2 {
            self.done = true;
            self.chosen = UpmixSynth::Bank;
        }
    }
}

/// A trial value: continuous aspects use the number, synth uses 0 = default (xfade), 1 = bank.
#[derive(Debug)]
pub enum Search {
    Cont(ContSearch),
    Synth(SynthSearch),
}

impl Search {
    pub fn new(a: Aspect) -> Self {
        match a.range() {
            Some((lo, hi, def)) => Search::Cont(ContSearch::new(lo, hi, def)),
            None => Search::Synth(SynthSearch::new()),
        }
    }
    pub fn pair(&self) -> Option<(f64, f64)> {
        match self {
            Search::Cont(c) => c.pair(),
            Search::Synth(s) => (!s.done).then_some((1.0, 0.0)),
        }
    }
    pub fn answer(&mut self, p: Pick) {
        match self {
            Search::Cont(c) => c.answer(p),
            Search::Synth(s) => s.answer(p),
        }
    }
    pub fn trials(&self) -> u32 {
        match self {
            Search::Cont(c) => c.trials(),
            Search::Synth(s) => s.trials,
        }
    }
    /// The current trial must show the pair in the opposite order of the previous trial.
    pub fn reverse_order(&self) -> bool {
        match self {
            Search::Cont(c) => c.reverse_order(),
            Search::Synth(s) => s.trials == 1 && !s.done,
        }
    }
    /// Max trials this aspect can take (for the "trial n/m" display).
    fn max_trials(&self) -> u32 {
        match self {
            Search::Cont(_) => 4,
            Search::Synth(_) => 2,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Answer parsing
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    One,
    Two,
    Same,
    Replay,
    Quit,
}

pub fn parse_answer(s: &str) -> Option<Answer> {
    match s.trim().to_ascii_lowercase().as_str() {
        "1" => Some(Answer::One),
        "2" => Some(Answer::Two),
        "s" | "same" => Some(Answer::Same),
        "r" | "replay" => Some(Answer::Replay),
        "q" | "quit" => Some(Answer::Quit),
        _ => None,
    }
}

fn parse_aspects(s: &str) -> Result<Vec<Aspect>, CliError> {
    let mut want = Vec::new();
    for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let a = Aspect::parse(w).ok_or_else(|| {
            CliError::Usage(format!(
                "--aspects: unknown aspect '{w}' (itd_scale, pinna_freq_scale, pinna_strength, upmix_synth)"
            ))
        })?;
        want.push(a);
    }
    if want.is_empty() {
        return Err(CliError::Usage(
            "--aspects needs at least one aspect".into(),
        ));
    }
    // The order is fixed (D-167): later aspects are judged with earlier choices applied.
    Ok(Aspect::ALL
        .into_iter()
        .filter(|a| want.contains(a))
        .collect())
}

// ---------------------------------------------------------------------------------------
// Stimuli (dry, deterministic) and level matching
// ---------------------------------------------------------------------------------------

pub type Stereo = (Vec<f32>, Vec<f32>);

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in [-1, 1).
    fn bipolar(&mut self) -> f32 {
        ((self.next() >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

fn ms(n: f64) -> usize {
    (n * 1e-3 * RATE as f64).round() as usize
}

/// Constant-power pan, p in [-1 (left), 1 (right)].
fn pan_gains(p: f32) -> (f32, f32) {
    let th = (p + 1.0) * std::f32::consts::FRAC_PI_4;
    (th.cos(), th.sin())
}

fn add_at(dst: &mut Stereo, at: usize, x: &[f32], pan: f32) {
    let (gl, gr) = pan_gains(pan);
    for (i, v) in x.iter().enumerate() {
        if let (Some(l), Some(r)) = (dst.0.get_mut(at + i), dst.1.get_mut(at + i)) {
            *l += v * gl;
            *r += v * gr;
        }
    }
}

fn silent(sec: f64) -> Stereo {
    let n = (sec * RATE as f64) as usize;
    (vec![0.0; n], vec![0.0; n])
}

/// White-noise burst with raised-cosine ramps.
fn noise_burst(rng: &mut Rng, len_ms: f64, ramp_ms: f64) -> Vec<f32> {
    let n = ms(len_ms);
    let rp = ms(ramp_ms).min(n / 2).max(1);
    (0..n)
        .map(|i| {
            let e = i.min(n - 1 - i);
            let g = if e < rp {
                0.5 - 0.5 * (std::f32::consts::PI * e as f32 / rp as f32).cos()
            } else {
                1.0
            };
            rng.bipolar() * g * 0.5
        })
        .collect()
}

/// Dry footstep: 100 ms noise, high-emphasised (strong 4-12 kHz), 2 ms attack, exp decay.
fn footstep(rng: &mut Rng) -> Vec<f32> {
    let n = ms(100.0);
    let w: Vec<f32> = (0..n + 2).map(|_| rng.bipolar()).collect();
    let mut y: Vec<f32> = (0..n)
        .map(|i| {
            // (1 - z^-1)(1 + 0.5 z^-1): zero at DC, up ~+6 dB across 4-12 kHz.
            let d0 = w[i + 1] - w[i];
            let d1 = w[i] - if i > 0 { w[i - 1] } else { 0.0 };
            let env = (-(i as f32) / (0.025 * RATE as f32)).exp()
                * (i as f32 / (0.002 * RATE as f32)).min(1.0);
            (d0 + 0.5 * d1) * env
        })
        .collect();
    let pk = y.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-9);
    y.iter_mut().for_each(|v| *v *= 0.5 / pk);
    y
}

/// Noise bursts sweeping hard left to hard right (10 x 90 ms every 240 ms, 2.5 s).
fn stim_sweep() -> Stereo {
    let mut rng = Rng(0x5eed_0001);
    let mut s = silent(2.5);
    for k in 0..10 {
        let b = noise_burst(&mut rng, 90.0, 5.0);
        add_at(&mut s, ms(240.0) * k, &b, -1.0 + 2.0 * k as f32 / 9.0);
    }
    s
}

/// The sweep, then dry footsteps at left / centre / right (twice), 4.6 s.
fn stim_sweep_steps() -> Stereo {
    let mut rng = Rng(0x5eed_0002);
    let mut s = silent(4.6);
    for k in 0..10 {
        let b = noise_burst(&mut rng, 90.0, 5.0);
        add_at(&mut s, ms(240.0) * k, &b, -1.0 + 2.0 * k as f32 / 9.0);
    }
    let t0 = ms(2800.0);
    for k in 0..6 {
        let f = footstep(&mut rng);
        add_at(&mut s, t0 + ms(300.0) * k, &f, [-0.9, 0.0, 0.9][k % 3]);
    }
    s
}

/// Dry footstep train: 100 ms bursts every 300 ms, 12 steps, 3.7 s.
fn stim_steps() -> Stereo {
    let mut rng = Rng(0x5eed_0003);
    let mut s = silent(3.7);
    for k in 0..12 {
        let f = footstep(&mut rng);
        add_at(&mut s, ms(300.0) * k, &f, [-0.6, 0.0, 0.6][k % 3]);
    }
    s
}

/// Dense music-like clip, 8 s: four chords of harmonic voices at three pan positions, bass,
/// a decorrelated noise bed (L/R independent) and panned percussion/effect bursts
/// (same idea as the generator in tools/edge_probe.py).
fn stim_music() -> Stereo {
    let mut rng = Rng(0x5eed_0004);
    let mut s = silent(8.0);
    let n = s.0.len();
    let chords: [[f32; 3]; 4] = [
        [220.0, 261.6, 329.6],
        [174.6, 220.0, 261.6],
        [261.6, 329.6, 392.0],
        [196.0, 246.9, 293.7],
    ];
    let seg = n / 4;
    for (ci, ch) in chords.iter().enumerate() {
        for (vi, &f0) in ch.iter().enumerate() {
            let pan = [-0.5f32, 0.0, 0.5][vi];
            let phases: Vec<f32> = (0..10)
                .map(|_| rng.bipolar() * std::f32::consts::PI)
                .collect();
            let v: Vec<f32> = (0..seg)
                .map(|i| {
                    let t = i as f32 / RATE as f32;
                    let env =
                        (t / 0.02).min(1.0) * ((seg - i) as f32 / (0.1 * RATE as f32)).min(1.0);
                    let mut x = 0.0;
                    for (h, ph) in phases.iter().enumerate() {
                        let hf = f0 * (h + 1) as f32;
                        if hf < 12_000.0 {
                            x +=
                                0.8f32.powi(h as i32) * (std::f32::consts::TAU * hf * t + ph).sin();
                        }
                    }
                    x * env * 0.12
                })
                .collect();
            add_at(&mut s, ci * seg, &v, pan);
        }
        let bass: Vec<f32> = (0..seg)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                (std::f32::consts::TAU * ch[0] * 0.5 * t).sin() * 0.25 * (t / 0.02).min(1.0)
            })
            .collect();
        add_at(&mut s, ci * seg, &bass, 0.0);
    }
    // Decorrelated bed.
    let (mut pl, mut pr) = (0.0f32, 0.0f32);
    for i in 0..n {
        pl = 0.9 * pl + rng.bipolar();
        pr = 0.9 * pr + rng.bipolar();
        s.0[i] += pl * 0.015;
        s.1[i] += pr * 0.015;
    }
    // Panned percussion every 250 ms, effect bursts every second sweeping the field.
    for k in 0..32 {
        let len = ms(80.0);
        let b: Vec<f32> = (0..len)
            .map(|i| rng.bipolar() * (-(i as f32) / (0.01 * RATE as f32)).exp() * 0.5)
            .collect();
        add_at(
            &mut s,
            ms(250.0) * k,
            &b,
            if k % 2 == 0 { -0.8 } else { 0.8 },
        );
    }
    for k in 0..8 {
        let b = noise_burst(&mut rng, 120.0, 10.0);
        add_at(
            &mut s,
            ms(1000.0) * k + ms(125.0),
            &b,
            -0.9 + 1.8 * k as f32 / 7.0,
        );
    }
    let pk =
        s.0.iter()
            .chain(&s.1)
            .fold(0.0f32, |m, v| m.max(v.abs()))
            .max(1e-9);
    s.0.iter_mut()
        .chain(s.1.iter_mut())
        .for_each(|v| *v *= 0.8 / pk);
    s
}

fn stimulus(a: Aspect) -> Stereo {
    match a {
        Aspect::ItdScale => stim_sweep(),
        Aspect::PinnaFreqScale => stim_sweep_steps(),
        Aspect::PinnaStrength => stim_steps(),
        Aspect::UpmixSynth => stim_music(),
    }
}

fn rms(s: &Stereo) -> f64 {
    let n = (s.0.len() + s.1.len()).max(1) as f64;
    let e: f64 =
        s.0.iter()
            .chain(&s.1)
            .map(|v| (*v as f64) * (*v as f64))
            .sum();
    (e / n).sqrt()
}

fn peak(s: &Stereo) -> f32 {
    s.0.iter().chain(&s.1).fold(0.0f32, |m, v| m.max(v.abs()))
}

fn scale(s: &mut Stereo, g: f32) {
    s.0.iter_mut().chain(s.1.iter_mut()).for_each(|v| *v *= g);
}

/// 10 ms fade in, 50 ms fade out (test files only).
fn fade(s: &mut Stereo) {
    let n = s.0.len();
    let fi = ms(10.0).min(n / 2);
    let fo = ms(50.0).min(n / 2);
    for ch in [&mut s.0, &mut s.1] {
        for (i, v) in ch.iter_mut().enumerate().take(fi) {
            *v *= 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / fi as f32).cos();
        }
        for (i, v) in ch.iter_mut().rev().enumerate().take(fo) {
            *v *= 0.5 - 0.5 * (std::f32::consts::PI * i as f32 / fo as f32).cos();
        }
    }
}

/// Both members of a pair to the same RMS (`TARGET_RMS_DB`), then jointly scaled down only
/// if either exceeds the -3 dBFS peak ceiling (keeps the pair's RMS equal).
pub fn level_match(a: &mut Stereo, b: &mut Stereo) {
    fade(a);
    fade(b);
    let target = 10f64.powf(TARGET_RMS_DB / 20.0);
    let (ra, rb) = (rms(a), rms(b));
    let ga = if ra > 0.0 { target / ra } else { 1.0 };
    let gb = if rb > 0.0 { target / rb } else { 1.0 };
    let pk = (peak(a) as f64 * ga).max(peak(b) as f64 * gb);
    let lim = if pk > PEAK_LIMIT as f64 {
        PEAK_LIMIT as f64 / pk
    } else {
        1.0
    };
    scale(a, (ga * lim) as f32);
    scale(b, (gb * lim) as f32);
}

fn write_wav(path: &Path, s: &Stereo) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w =
        hound::WavWriter::create(path, spec).map_err(|e| format!("{}: {e}", path.display()))?;
    for (l, r) in s.0.iter().zip(&s.1) {
        w.write_sample(*l).map_err(|e| e.to_string())?;
        w.write_sample(*r).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------
// Rendering (same Renderer path as `hrtfctl render`)
// ---------------------------------------------------------------------------------------

/// Render settings the node would use for a stereo sink, from `hrtf.toml` (same keys and
/// defaults as `hrtf_pw::config::NodeConfig`; `node_view_matches_node_parser` compares them).
#[derive(Clone, Debug)]
pub struct RenderSettings {
    pub upmix: bool,
    pub mode: UpmixMode,
    pub lf_crossover_hz: f64,
    pub lfe_gain_db: f64,
    pub block: usize,
    pub room: Option<hrtf_core::RoomParams>,
    /// `[render] pan_center` (D-240); not a fit aspect, only mirrored so previews match the node.
    pub pan_center: f64,
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings {
            upmix: true,
            mode: UpmixMode::default(),
            lf_crossover_hz: 250.0,
            lfe_gain_db: -6.0,
            block: 128,
            room: None,
            pan_center: hrtf_core::UpmixParams::default().pan_center,
        }
    }
}

/// What `fit` needs from the config. `problems` = everything the node's strict parser would
/// reject (the node would refuse to start with this file); `fit` warns and goes on with the
/// defaults for the values it could not read.
#[derive(Clone, Debug)]
pub struct NodeView {
    pub rs: RenderSettings,
    pub personal: PersonalSettings,
    pub node_name: String,
    /// `[hrtf] sofa|hrir` as written, resolved with the node's search order (None = default).
    pub hrir: Option<PathBuf>,
    pub problems: Vec<String>,
}

fn resolve_hrir(raw: &Path, base: &Path) -> Result<PathBuf, String> {
    let mut tried = Vec::new();
    let mut cand = Vec::new();
    cand.push(if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        base.join(raw)
    });
    if let Some(n) = raw.file_name() {
        if let Some(d) = std::env::var_os("HRTF_LINUX_DATA").filter(|d| !d.is_empty()) {
            cand.push(Path::new(&d).join("hrtf").join(n));
            cand.push(Path::new(&d).join(n));
        }
        if let Some(exe) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            cand.push(exe.join("../../data/hrtf").join(n));
            cand.push(exe.join("../share/hrtf-linux/hrtf").join(n));
        }
        cand.push(Path::new("/usr/local/share/hrtf-linux/hrtf").join(n));
        cand.push(Path::new("/usr/share/hrtf-linux/hrtf").join(n));
    }
    for c in cand {
        if c.is_file() {
            return Ok(c);
        }
        tried.push(c.display().to_string());
    }
    Err(format!("HRIR file not found (tried {})", tried.join(", ")))
}

/// Parse `hrtf.toml` text the way the node does (keys, types, ranges, room/headphone
/// logic); never fails: problems are collected.
pub fn parse_node_view(text: &str, base: &Path) -> NodeView {
    let mut v = NodeView {
        rs: RenderSettings::default(),
        personal: PersonalSettings::default(),
        node_name: "hrtf.sink".into(),
        hrir: None,
        problems: Vec::new(),
    };
    let t: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            v.problems.push(format!("TOML: {e}"));
            return v;
        }
    };
    let num = |x: &toml::Value| match x {
        toml::Value::Float(f) => Some(*f),
        toml::Value::Integer(i) => Some(*i as f64),
        _ => None,
    };
    let mut room: Option<hrtf_core::RoomPreset> = None;
    let mut overrides: Vec<(String, f64)> = Vec::new();
    let mut headphone = hrtf_core::HeadphoneType::None;
    let mut block: Option<i64> = None;
    let mut problems: Vec<String> = Vec::new();
    for sec in ["hrtf", "render", "headphone", "node"] {
        let tab = match t.get(sec) {
            None => continue,
            Some(toml::Value::Table(s)) => s,
            Some(_) => {
                problems.push(format!("[{sec}] must be a table"));
                continue;
            }
        };
        for (k, x) in tab {
            let mut report = |m: String| problems.push(m);
            match (sec, k.as_str()) {
                ("hrtf", "sofa" | "hrir") => match x.as_str() {
                    Some(p) => match resolve_hrir(Path::new(p), base) {
                        Ok(p) => v.hrir = Some(p),
                        Err(e) => report(format!("[hrtf] {k}: {e}")),
                    },
                    None => report(format!("[{sec}] {k}: expected {}", "a string")),
                },
                ("render", "upmix") => match x.as_bool() {
                    Some(b) => v.rs.upmix = b,
                    None => report(format!("[{sec}] {k}: expected {}", "true/false")),
                },
                ("render", "lf_crossover_hz") => match num(x) {
                    Some(f) => v.rs.lf_crossover_hz = f,
                    None => report(format!("[{sec}] {k}: expected {}", "a number")),
                },
                ("render", "lfe_gain_db") => match num(x) {
                    Some(f) => v.rs.lfe_gain_db = f,
                    None => report(format!("[{sec}] {k}: expected {}", "a number")),
                },
                ("render", "upmix_mode") => match x.as_str().and_then(UpmixMode::parse) {
                    Some(m) => v.rs.mode = m,
                    None => report(format!(
                        "[{sec}] {k}: expected {}",
                        "auto|relocate|passthrough"
                    )),
                },
                ("render", "upmix_synth") => {
                    if x.as_str().and_then(UpmixSynth::parse).is_none() {
                        report(format!("[{sec}] {k}: expected {}", "bin|bank|xfade"));
                    }
                }
                ("render", "pan_center") => match num(x) {
                    Some(f) if (0.25..=1.0).contains(&f) => v.rs.pan_center = f,
                    _ => report(format!(
                        "[{sec}] {k}: expected {}",
                        "a number in 0.25..=1.0"
                    )),
                },
                ("render", "room") => match x.as_str().and_then(hrtf_core::RoomPreset::parse) {
                    Some(r) => room = Some(r),
                    None => report(format!(
                        "[{sec}] {k}: expected {}",
                        "off|light|medium|custom"
                    )),
                },
                ("render", pk) if PersonalSettings::KEYS.contains(&pk) => match num(x) {
                    Some(f) => {
                        let _ = v.personal.set(pk, f);
                    }
                    None => report(format!("[{sec}] {k}: expected {}", "a number")),
                },
                ("render", rk)
                    if rk.starts_with("room_")
                        && hrtf_core::RoomParams::KEYS.contains(&&rk["room_".len()..]) =>
                {
                    match num(x) {
                        Some(f) => overrides.push((rk["room_".len()..].to_string(), f)),
                        None => report(format!("[{sec}] {k}: expected {}", "a number")),
                    }
                }
                ("render", _) => report(format!("[{sec}] unknown key '{k}'")),
                ("headphone", "type") => match x.as_str().and_then(hrtf_core::HeadphoneType::parse)
                {
                    Some(h) => headphone = h,
                    None => report(format!("[{sec}] {k}: expected {}", "none|open|closed")),
                },
                ("headphone", _) => report(format!("[{sec}] unknown key '{k}'")),
                ("node", "name") => match x.as_str() {
                    Some(n) => v.node_name = n.to_string(),
                    None => report(format!("[{sec}] {k}: expected {}", "a string")),
                },
                ("node", "block") => match x.as_integer() {
                    Some(b) if b >= 0 => block = Some(b),
                    _ => report(format!(
                        "[{sec}] {k}: expected {}",
                        "a non-negative integer"
                    )),
                },
                ("node", "description" | "target" | "socket") => {
                    if x.as_str().is_none() {
                        report(format!("[{sec}] {k}: expected {}", "a string"));
                    }
                }
                ("node", "layout") => {
                    if x.as_str().and_then(Layout::parse).is_none() {
                        report(format!("[{sec}] {k}: expected {}", "mono|stereo|5.1|7.1"));
                    }
                }
                ("node", "bypass" | "measure") => {
                    if x.as_bool().is_none() {
                        report(format!("[{sec}] {k}: expected {}", "true/false"));
                    }
                }
                ("node", "max_quantum") => {
                    if !x.as_integer().is_some_and(|i| i >= 0) {
                        report(format!(
                            "[{sec}] {k}: expected {}",
                            "a non-negative integer"
                        ));
                    }
                }
                ("node", "fade_ms" | "idle_grace_s") => {
                    if num(x).is_none() {
                        report(format!("[{sec}] {k}: expected {}", "a number"));
                    }
                }
                ("node", _) => report(format!("[{sec}] unknown key '{k}'")),
                _ => report(format!("[{sec}] unknown key '{k}'")),
            }
        }
    }
    v.problems.append(&mut problems);
    if let Some(b) = block {
        if (16..=8192).contains(&b) && (b as u64).is_power_of_two() {
            v.rs.block = b as usize;
        } else {
            v.problems.push(format!(
                "[node] block {b} must be a power of two in 16..=8192"
            ));
        }
    }
    if let Err(e) = v.personal.validate() {
        v.problems.push(format!("[render] {e}"));
        let keep = v.personal;
        v.personal = PersonalSettings::default();
        // keep the values that are individually valid so a typo in one key does not hide the rest
        for k in PersonalSettings::KEYS {
            let mut p = PersonalSettings::default();
            if p.set(k, keep.get(k).unwrap_or(1.0)).is_ok() && p.validate().is_ok() {
                let _ = v.personal.set(k, keep.get(k).unwrap_or(1.0));
            }
        }
    }
    if v.node_name.is_empty() || v.node_name.contains(char::is_whitespace) {
        v.problems.push(format!(
            "node name '{}' must be non-empty, no spaces",
            v.node_name
        ));
    }
    let preset = hrtf_core::room::effective_preset(room, headphone);
    let mut params = preset.params();
    match &mut params {
        None if !overrides.is_empty() => v.problems.push(
            "[render] room_* keys need room = light|medium|custom (or a [headphone] type)".into(),
        ),
        None => {}
        Some(p) => {
            for (k, x) in &overrides {
                if let Err(e) = p.set(k, *x) {
                    v.problems.push(format!("[render] {e}"));
                }
            }
            if let Err(e) = p.validate(44100.0) {
                v.problems.push(e.to_string());
            }
        }
    }
    v.rs.room = params;
    v
}

/// Read and parse the config. A missing file is fine (defaults); unreadable is an error.
pub fn read_node_view(path: &Path) -> Result<NodeView, String> {
    let base = path.parent().unwrap_or(Path::new("."));
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(parse_node_view(&t, base)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(parse_node_view("", base)),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn pkey(p: &PersonalSettings) -> [u64; 4] {
    [
        p.pinna_strength.to_bits(),
        p.pinna_smooth_oct.to_bits(),
        p.itd_scale.to_bits(),
        p.pinna_freq_scale.to_bits(),
    ]
}

/// Builds Hrtf sets per personal settings (cached) and renders stereo stimuli.
pub struct Engine {
    raw: HrirSet,
    rs: RenderSettings,
    sets: HashMap<[u64; 4], Hrtf>,
}

impl Engine {
    pub fn new(hrir: &Path, rs: RenderSettings) -> Result<Self, String> {
        let raw = HrirSet::load(hrir).map_err(|e| format!("{}: {e}", hrir.display()))?;
        Ok(Engine {
            raw,
            rs,
            sets: HashMap::new(),
        })
    }

    pub fn render(
        &mut self,
        input: &Stereo,
        p: &PersonalSettings,
        synth: UpmixSynth,
    ) -> Result<Stereo, String> {
        let key = pkey(p);
        if !self.sets.contains_key(&key) {
            let h = p.build(&self.raw, RATE as f64).map_err(|e| e.to_string())?;
            self.sets.insert(key, h);
        }
        let hrtf = &self.sets[&key];
        let block = self.rs.block;
        let mut cfg = RenderConfig::new(Layout::Stereo, self.rs.upmix, block);
        cfg.lfe_gain_db = self.rs.lfe_gain_db;
        cfg.lf_crossover_hz = self.rs.lf_crossover_hz;
        cfg.upmix_params.mode = self.rs.mode;
        cfg.upmix_params.synth = synth;
        cfg.upmix_params.pan_center = self.rs.pan_center;
        cfg.room = self.rs.room;
        let mut r = Renderer::new(hrtf, RATE as f64, cfg).map_err(|e| e.to_string())?;
        let _fp = hrtf_core::rt::enable_ftz_daz();
        let n_in = input.0.len();
        let n_out = n_in + hrtf.set.ir_len() + hrtf.eq_fir.len() - 2;
        let nblocks = n_out.div_ceil(block);
        let mut ol = vec![0.0f32; nblocks * block];
        let mut or = vec![0.0f32; nblocks * block];
        let mut bl = vec![0.0f32; block];
        let mut br = vec![0.0f32; block];
        for k in 0..nblocks {
            let lo = k * block;
            bl.fill(0.0);
            br.fill(0.0);
            if lo < n_in {
                let hi = (lo + block).min(n_in);
                bl[..hi - lo].copy_from_slice(&input.0[lo..hi]);
                br[..hi - lo].copy_from_slice(&input.1[lo..hi]);
            }
            r.process(
                &[bl.as_slice(), br.as_slice()],
                &mut ol[lo..lo + block],
                &mut or[lo..lo + block],
            );
        }
        if r.fault() {
            return Err("renderer reported a fault (stimulus not trustworthy)".into());
        }
        ol.truncate(n_out);
        or.truncate(n_out);
        Ok((ol, or))
    }
}

// ---------------------------------------------------------------------------------------
// Player / Input abstractions
// ---------------------------------------------------------------------------------------

pub trait Player {
    fn play(&mut self, path: &Path) -> Result<(), String>;
    fn pause(&mut self, ms: u64);
}

/// `pw-cat --playback FILE` on the current default sink (no target, no volume changes).
pub struct PwCat;

impl Player for PwCat {
    fn play(&mut self, path: &Path) -> Result<(), String> {
        let st = std::process::Command::new("pw-cat")
            .arg("--playback")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|e| format!("cannot run pw-cat: {e} (is pipewire-utils installed?)"))?;
        if st.success() {
            Ok(())
        } else {
            Err(format!("pw-cat --playback {} failed: {st}", path.display()))
        }
    }
    fn pause(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

pub trait Input {
    /// One line (no newline), `None` at end of input.
    fn read(&mut self) -> Option<String>;
    fn scripted(&self) -> bool;
}

pub struct StdinInput;

impl Input for StdinInput {
    fn read(&mut self) -> Option<String> {
        let mut s = String::new();
        match std::io::stdin().lock().read_line(&mut s) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(s.trim_end_matches(['\n', '\r']).to_string()),
        }
    }
    fn scripted(&self) -> bool {
        false
    }
}

pub struct ScriptInput(pub VecDeque<String>);

impl ScriptInput {
    pub fn parse(list: &str) -> Self {
        ScriptInput(
            list.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        )
    }
}

impl Input for ScriptInput {
    fn read(&mut self) -> Option<String> {
        self.0.pop_front()
    }
    fn scripted(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------------------
// Config merge, backup, reset
// ---------------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Clone)]
pub struct Change {
    pub old: Option<String>,
    pub new: String,
}

fn is_header(t: &str) -> bool {
    t.starts_with('[')
}

/// (start, end) line range of the body of the first `[render]` section.
fn render_range(lines: &[String]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| {
        let t = l.trim();
        is_header(t)
            && !t.starts_with("[[")
            && t.trim_start_matches('[').split(']').next().map(str::trim) == Some("render")
    })?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| is_header(l.trim()))
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start + 1, end))
}

/// Merge `key = value` lines into `[render]` of `text`: replace an existing (uncommented)
/// key keeping indentation and trailing comment, else append at the end of the section (or
/// a new `[render]` section). `only_existing` skips absent keys (used by `--reset`).
/// Everything else is untouched; applying it twice changes nothing.
pub fn merge_render(
    text: &str,
    kv: &[(String, String)],
    only_existing: bool,
) -> (String, Vec<Change>) {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut changes = Vec::new();
    for (k, v) in kv {
        let found = render_range(&lines).and_then(|(s, e)| {
            (s..e).find(|&i| {
                let t = lines[i].trim_start();
                !t.starts_with('#')
                    && t.strip_prefix(k.as_str())
                        .is_some_and(|r| r.trim_start().starts_with('='))
            })
        });
        if let Some(i) = found {
            let old = lines[i].clone();
            let indent: String = old.chars().take_while(|c| c.is_whitespace()).collect();
            let after_eq = old.split_once('=').map_or("", |(_, r)| r);
            let comment = after_eq
                .find('#')
                .map(|p| format!("  {}", after_eq[p..].trim_end()))
                .unwrap_or_default();
            let new = format!("{indent}{k} = {v}{comment}");
            if new != old {
                lines[i] = new.clone();
                changes.push(Change {
                    old: Some(old),
                    new,
                });
            }
        } else if !only_existing {
            let new = format!("{k} = {v}");
            match render_range(&lines) {
                Some((s, e)) => {
                    let at = (s..e)
                        .rev()
                        .find(|&i| !lines[i].trim().is_empty())
                        .map_or(s, |i| i + 1);
                    lines.insert(at, new.clone());
                }
                None => {
                    if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                        lines.push(String::new());
                    }
                    lines.push("[render]".into());
                    lines.push(new.clone());
                }
            }
            changes.push(Change { old: None, new });
        }
    }
    let mut out = lines.join("\n");
    if !lines.is_empty() {
        out.push('\n');
    }
    (out, changes)
}

/// Why the text-level merge cannot be trusted for this file (None = shapes are supported).
fn shape_problem(text: &str) -> Option<String> {
    let t: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return Some(format!("the config is not valid TOML ({e})")),
    };
    if t.get("render").is_some_and(|r| !r.is_table()) {
        return Some("[render] is not a table".into());
    }
    let (mut headers, mut in_section, mut in_render) = (0, false, false);
    for l in text.lines() {
        let tl = l.trim();
        if tl.is_empty() || tl.starts_with('#') {
            continue;
        }
        if tl.starts_with('[') {
            in_section = true;
            let name = tl
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or("")
                .trim();
            let bare = name.trim_matches(['"', '\'']);
            let array = tl.starts_with("[[");
            in_render = name == "render" && !array;
            if bare == "render" {
                if name != "render" || array {
                    return Some("[render] is written in a form the merge cannot edit".into());
                }
                headers += 1;
            }
            if bare.starts_with("render.") || name.starts_with("\"render\"") {
                return Some("a [render.*] sub-table exists".into());
            }
            continue;
        }
        if !in_section {
            let k = tl.trim_start_matches(['"', '\'']);
            if let Some(r) = k.strip_prefix("render") {
                let r = r.trim_start_matches(['"', '\'']);
                if r.starts_with(|c: char| c.is_whitespace() || c == '=' || c == '.') {
                    return Some(
                        "render is defined at the top level (inline table or dotted key)".into(),
                    );
                }
            }
        }
        if in_render {
            if tl.starts_with(['"', '\'']) {
                return Some("[render] contains a quoted key".into());
            }
            let Some((_, val)) = tl.split_once('=') else {
                return Some("[render] contains a line that is not `key = value`".into());
            };
            let val = val.trim_start();
            if val.starts_with(['[', '{']) || val.starts_with("\"\"\"") || val.starts_with("'''") {
                return Some(
                    "[render] contains an array, inline table or multi-line string".into(),
                );
            }
        }
    }
    if headers > 1 {
        return Some("[render] appears more than once".into());
    }
    None
}

fn toml_value(v: &str) -> Result<toml::Value, String> {
    let t: toml::Table = format!("v = {v}")
        .parse()
        .map_err(|e| format!("bad value '{v}': {e}"))?;
    t.get("v").cloned().ok_or_else(|| "bad value".to_string())
}

/// `merge_render` guarded: refuse unsupported shapes, then re-parse the merged text and
/// check that it equals the original with exactly the fitted `[render]` values set.
/// `Err(reason)` = take the manual path (nothing may be written).
pub fn plan_merge(
    text: &str,
    kv: &[(String, String)],
    only_existing: bool,
) -> Result<(String, Vec<Change>), String> {
    if let Some(p) = shape_problem(text) {
        return Err(p);
    }
    let old: toml::Table = text.parse().map_err(|e| format!("{e}"))?;
    let (new, changes) = merge_render(text, kv, only_existing);
    let newt: toml::Table = new
        .parse()
        .map_err(|e| format!("the merged text is not valid TOML ({e})"))?;
    let mut want = old.clone();
    let existing: Vec<String> = old
        .get("render")
        .and_then(|r| r.as_table())
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default();
    for (k, v) in kv {
        if only_existing && !existing.contains(k) {
            continue;
        }
        let r = want
            .entry("render")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let Some(r) = r.as_table_mut() {
            r.insert(k.clone(), toml_value(v)?);
        }
    }
    if want != newt {
        return Err("the merged file does not match the intended result".into());
    }
    Ok((new, changes))
}

/// How many `.bak-fit-*` backups are kept.
const KEEP_BACKUPS: usize = 5;

/// `hrtf.toml.bak-fit-YYYYMMDD` (with `-2`, `-3`... if that name is taken), next to the
/// config path (a symlink's target is what gets copied). `None` when there is no config yet.
pub fn backup_config(path: &Path, ymd: &str) -> Result<Option<PathBuf>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .ok_or_else(|| format!("bad config path {}", path.display()))?
        .to_string_lossy()
        .to_string();
    let mut n = 1;
    loop {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!("-{n}")
        };
        let b = path.with_file_name(format!("{name}.bak-fit-{ymd}{suffix}"));
        if !b.exists() {
            std::fs::copy(path, &b).map_err(|e| format!("backup {}: {e}", b.display()))?;
            rotate_backups(path);
            return Ok(Some(b));
        }
        n += 1;
    }
}

/// Keep only the newest `KEEP_BACKUPS` `.bak-fit-*` files (ordered by date, then counter).
fn rotate_backups(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let prefix = format!("{}.bak-fit-", name.to_string_lossy());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut v: Vec<(String, u32, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            let rest = n.strip_prefix(&prefix)?;
            let (d, c) = rest.split_once('-').unwrap_or((rest, "1"));
            Some((d.to_string(), c.parse().unwrap_or(1), e.path()))
        })
        .collect();
    v.sort();
    let extra = v.len().saturating_sub(KEEP_BACKUPS);
    for (_, _, p) in v.into_iter().take(extra) {
        let _ = std::fs::remove_file(p);
    }
}

/// Result of an attempt to change the config.
#[derive(Debug)]
pub enum Applied {
    NoChange,
    Written {
        changes: Vec<Change>,
        backup: Option<PathBuf>,
        target: PathBuf,
    },
    /// Nothing was changed; the reason (the user pastes the lines by hand).
    Manual(String),
}

/// Guarded merge, backup, atomic write (temp file in the target's directory, fsync, same
/// mode, rename, fsync dir). A symlinked config is written through to its target; a
/// read-only or dangling one takes the manual path. No write when nothing changes.
pub fn apply_to_config(
    path: &Path,
    kv: &[(String, String)],
    only_existing: bool,
    ymd: &str,
) -> Applied {
    if path.symlink_metadata().is_ok() && !path.exists() {
        return Applied::Manual(format!("{} is a dangling symlink", path.display()));
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Applied::Manual(format!("{}: {e}", path.display())),
    };
    let (new, changes) = match plan_merge(&text, kv, only_existing) {
        Ok(x) => x,
        Err(r) => return Applied::Manual(r),
    };
    if changes.is_empty() {
        return Applied::NoChange;
    }
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let meta = std::fs::metadata(&target).ok();
    if meta.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Applied::Manual(format!("{} is read-only", target.display()));
    }
    let backup = match backup_config(path, ymd) {
        Ok(b) => b,
        Err(e) => return Applied::Manual(e),
    };
    let write = || -> Result<(), String> {
        let dir = target.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let fname = target
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let tmp = dir.join(format!(".{fname}.fit-tmp"));
        let res = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(new.as_bytes())?;
            if let Some(m) = &meta {
                f.set_permissions(m.permissions())?;
            }
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, &target)
        })();
        if let Err(e) = res {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{}: {e}", target.display()));
        }
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    };
    match write() {
        Ok(()) => Applied::Written {
            changes,
            backup,
            target,
        },
        Err(e) => Applied::Manual(e),
    }
}

fn fmt_f(v: f64) -> String {
    format!("{v:?}")
}

fn synth_val(s: UpmixSynth) -> String {
    format!("\"{}\"", s.name())
}

/// `(key, rendered TOML value)` of the fitted aspects.
pub fn toml_pairs(
    p: &PersonalSettings,
    synth: UpmixSynth,
    aspects: &[Aspect],
) -> Vec<(String, String)> {
    aspects
        .iter()
        .map(|a| {
            let v = match a {
                Aspect::UpmixSynth => synth_val(synth),
                _ => fmt_f(p.get(a.key()).unwrap_or(f64::NAN)),
            };
            (a.key().to_string(), v)
        })
        .collect()
}

/// What the config at `path` resolves to now for the fitted keys (defaults for absent keys
/// or an unreadable file).
fn current_values(path: &Path) -> (PersonalSettings, UpmixSynth) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (PersonalSettings::default(), UpmixSynth::default());
    };
    let base = path.parent().unwrap_or(Path::new("."));
    let p = parse_node_view(&text, base).personal;
    let synth = text
        .parse::<toml::Table>()
        .ok()
        .and_then(|t| {
            t.get("render")?
                .get("upmix_synth")?
                .as_str()
                .and_then(UpmixSynth::parse)
        })
        .unwrap_or(UpmixSynth::default());
    (p, synth)
}

fn reset_pairs() -> Vec<(String, String)> {
    toml_pairs(
        &PersonalSettings::default(),
        UpmixSynth::default(),
        &Aspect::ALL,
    )
}

// ---------------------------------------------------------------------------------------
// Date, sink description
// ---------------------------------------------------------------------------------------

/// (year, month, day) in UTC from days since 1970-01-01 (Hinnant's civil_from_days).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `key = "value"` from `wpctl inspect` output (a leading `*` marks changed props).
fn inspect_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let t = l.trim().trim_start_matches('*').trim();
        let r = t.strip_prefix(key)?.trim_start().strip_prefix('=')?;
        Some(r.trim().trim_matches('"').to_string())
    })
}

/// (description, node.name) of `wpctl inspect` output.
pub fn parse_inspect(text: &str) -> (Option<String>, Option<String>) {
    let name = inspect_value(text, "node.name");
    let desc = inspect_value(text, "node.description")
        .or_else(|| inspect_value(text, "node.nick"))
        .or_else(|| name.clone());
    (desc, name)
}

/// The default sink (read-only `wpctl inspect`), if available.
fn default_sink_info() -> (Option<String>, Option<String>) {
    let Ok(o) = std::process::Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return (None, None);
    };
    if !o.status.success() {
        return (None, None);
    }
    parse_inspect(&String::from_utf8_lossy(&o.stdout))
}

/// Refuse when the default output is the HRTF sink itself: the test files are already
/// rendered, playing them there would render them twice.
pub fn guard_not_hrtf_sink(sink_name: Option<&str>, node_name: &str) -> Result<(), String> {
    if sink_name == Some(node_name) {
        return Err(format!(
            "the default output is the HRTF sink ('{node_name}'): run `hrtfctl off` first, then run `hrtfctl fit` again (the test sounds are already binaural and must not be rendered twice)"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------------------

pub struct Ctx {
    pub out: Box<dyn Write>,
    pub input: Box<dyn Input>,
    pub player: Box<dyn Player>,
    pub engine: Option<Engine>,
    pub tmp: PathBuf,
    pub config: PathBuf,
    pub state_dir: Option<PathBuf>,
    pub sink: Option<String>,
    /// `node.name` of the default sink (guard against the HRTF sink).
    pub sink_name: Option<String>,
    /// Configured node name (`[node] name`, default hrtf.sink).
    pub node_name: String,
    pub rs: RenderSettings,
    /// Config problems the node would reject (printed as warnings).
    pub warnings: Vec<String>,
    /// A/B order seed: fixed for --answers, clock-based when interactive.
    pub seed: u64,
    pub date: String,
}

macro_rules! say {
    ($c:expr) => {{ let _ = writeln!($c.out); }};
    ($c:expr, $($a:tt)*) => {{ let _ = writeln!($c.out, $($a)*); }};
}

impl Ctx {
    fn ask(&mut self, prompt: &str) -> Option<String> {
        let _ = write!(self.out, "{prompt}");
        let _ = self.out.flush();
        let r = self.input.read();
        if self.input.scripted() {
            match &r {
                Some(a) => {
                    let _ = writeln!(self.out, "{a}");
                }
                None => {
                    let _ = writeln!(self.out);
                }
            }
        }
        r
    }
}

pub struct AspectResult {
    pub aspect: Aspect,
    pub default: String,
    pub chosen: String,
    pub trials: u32,
    pub log: Vec<String>,
}

pub enum Outcome {
    Done(Vec<AspectResult>, PersonalSettings, UpmixSynth),
    Quit,
}

fn fmt_val(a: Aspect, v: f64) -> String {
    if a == Aspect::UpmixSynth {
        (if v >= 0.5 {
            "bank"
        } else {
            UpmixSynth::default().name()
        })
        .to_string()
    } else {
        format!("{v:.2}")
    }
}

fn set_value(a: Aspect, v: f64, p: &mut PersonalSettings, synth: &mut UpmixSynth) {
    if a == Aspect::UpmixSynth {
        *synth = if v >= 0.5 {
            UpmixSynth::Bank
        } else {
            UpmixSynth::default()
        };
    } else {
        let _ = p.set(a.key(), v);
    }
}

/// Run the whole test. `start` is the personal state before the test (fitted aspects at
/// default, the rest as in the config).
/// A/B order of the next trial: random, except that a confirmation trial is shown in the
/// opposite order of the one before it.
pub fn next_order(rng: &mut Rng, search: &Search, prev_x_first: bool) -> bool {
    if search.reverse_order() {
        !prev_x_first
    } else {
        (rng.next() >> 33) & 1 == 0
    }
}

/// Map the listener's answer (1 = A, 2 = B) to the search's X/Y view.
pub fn to_pick(ans: Answer, x_first: bool) -> Pick {
    match ans {
        Answer::One => {
            if x_first {
                Pick::X
            } else {
                Pick::Y
            }
        }
        Answer::Two => {
            if x_first {
                Pick::Y
            } else {
                Pick::X
            }
        }
        _ => Pick::Same,
    }
}

pub fn run_session(
    c: &mut Ctx,
    aspects: &[Aspect],
    start: PersonalSettings,
) -> Result<Outcome, String> {
    let mut cur = start;
    let mut synth = UpmixSynth::default();
    let mut rng = Rng(c.seed | 1);
    let mut prev_x_first = false;
    let mut results = Vec::new();
    for &a in aspects {
        let mut search = Search::new(a);
        let stim = stimulus(a);
        let mut log = Vec::new();
        say!(c);
        say!(c, "== {} ==", a.title());
        say!(c, "{}", a.question());
        if a == Aspect::UpmixSynth {
            say!(
                c,
                "Note: 'bank' removes crackle on dense music, but it places mixtures of sounds"
            );
            say!(
                c,
                "less precisely and uses about 1.85x the CPU. Location accuracy is this project's"
            );
            say!(
                c,
                "top priority, so bank is only chosen if it wins in BOTH orders (2 trials)."
            );
        }
        while let Some((x, y)) = search.pair() {
            let n = search.trials() + 1;
            let x_first = next_order(&mut rng, &search, prev_x_first);
            prev_x_first = x_first;
            let (av, bv) = if x_first { (x, y) } else { (y, x) };
            let mut files = Vec::new();
            let mut rendered = Vec::new();
            for v in [av, bv] {
                let (mut p, mut s) = (cur, synth);
                set_value(a, v, &mut p, &mut s);
                let eng = c.engine.as_mut().ok_or("no render engine")?;
                rendered.push(eng.render(&stim, &p, s)?);
            }
            let mut rb = rendered.pop().ok_or("render")?;
            let mut ra = rendered.pop().ok_or("render")?;
            level_match(&mut ra, &mut rb);
            for (tag, st) in [("a", &ra), ("b", &rb)] {
                let f = c.tmp.join(format!("{}_{n}_{tag}.wav", a.key()));
                write_wav(&f, st)?;
                files.push(f);
            }
            say!(c);
            say!(c, "Trial {n} of up to {}", search.max_trials());
            let mut replay = true;
            let ans = loop {
                if replay {
                    say!(c, "  playing A ...");
                    c.player.play(&files[0])?;
                    c.player.pause(GAP_MS);
                    say!(c, "  playing B ...");
                    c.player.play(&files[1])?;
                    replay = false;
                }
                let line = c
                    .ask("  [1] A  [2] B  [s] same  [r] replay  [q] quit > ")
                    .ok_or("input ended before the test finished (nothing was changed)")?;
                match parse_answer(&line) {
                    Some(Answer::Replay) => replay = true,
                    Some(ans) => break ans,
                    None if c.input.scripted() => {
                        return Err(format!("invalid scripted answer '{line}'"))
                    }
                    None => say!(c, "  please answer 1, 2, s, r or q"),
                }
            };
            let pick = match ans {
                Answer::Quit => return Ok(Outcome::Quit),
                _ => to_pick(ans, x_first),
            };
            log.push(format!(
                "{}#{n} A={} B={} -> {}",
                a.key(),
                fmt_val(a, av),
                fmt_val(a, bv),
                match ans {
                    Answer::One => "1",
                    Answer::Two => "2",
                    _ => "s",
                }
            ));
            search.answer(pick);
        }
        let (def, chosen) = match &search {
            Search::Cont(cs) => match a.range() {
                Some((_, _, d)) => (d, cs.chosen()),
                None => (0.0, 0.0),
            },
            Search::Synth(s) => (
                0.0,
                if s.chosen == UpmixSynth::Bank {
                    1.0
                } else {
                    0.0
                },
            ),
        };
        set_value(a, chosen, &mut cur, &mut synth);
        results.push(AspectResult {
            aspect: a,
            default: fmt_val(a, def),
            chosen: fmt_val(a, chosen),
            trials: search.trials(),
            log,
        });
    }
    Ok(Outcome::Done(results, cur, synth))
}

fn start_screen(c: &mut Ctx, aspects: &[Aspect]) -> bool {
    say!(c, "hrtfctl fit - calibration");
    say!(c);
    say!(
        c,
        "{} aspects, about 10-14 short trials, a few minutes. Each trial plays two short sounds (A then B);",
        aspects.len()
    );
    say!(
        c,
        "you say which one is better, or that they sound the same. A change from the default must"
    );
    say!(
        c,
        "win in both A/B orders, so some pairs are repeated swapped; that is intended."
    );
    say!(
        c,
        "Aspects: {}",
        aspects
            .iter()
            .map(|a| a.key())
            .collect::<Vec<_>>()
            .join(", ")
    );
    say!(c);
    say!(c, "Before you start:");
    say!(
        c,
        "  - wear the headphones you will game with (the result is tuned to them);"
    );
    say!(
        c,
        "  - set a comfortable volume now; this tool never changes it."
    );
    match c.sink.clone() {
        Some(s) => say!(c, "  - output used: {s} (the current default sink)"),
        None => say!(c, "  - output used: current default sink (name unknown)"),
    }
    say!(c);
    say!(
        c,
        "Nothing is changed until you confirm at the end. Press q at any prompt to quit."
    );
    if c.input.scripted() {
        return true;
    }
    match c.ask("Press Enter to start, q to quit > ") {
        Some(l) => !matches!(l.trim().to_ascii_lowercase().as_str(), "q" | "quit"),
        None => false,
    }
}

fn result_json(
    c: &Ctx,
    res: &[AspectResult],
    p: &PersonalSettings,
    synth: UpmixSynth,
    hrir: &Path,
) -> String {
    use json::Val;
    let mut o: json::Obj = vec![
        ("date".into(), Val::Str(c.date.clone())),
        (
            "output".into(),
            Val::Str(c.sink.clone().unwrap_or_else(|| "unknown".into())),
        ),
        ("hrir".into(), Val::Str(hrir.display().to_string())),
    ];
    for k in PersonalSettings::KEYS {
        o.push((k.into(), Val::Num(fmt_f(p.get(k).unwrap_or(f64::NAN)))));
    }
    o.push(("upmix_synth".into(), Val::Str(synth.name().into())));
    for r in res {
        o.push((
            format!("trials_{}", r.aspect.key()),
            Val::Num(r.trials.to_string()),
        ));
    }
    let log: Vec<&str> = res
        .iter()
        .flat_map(|r| r.log.iter().map(String::as_str))
        .collect();
    o.push(("log".into(), Val::Str(log.join("; "))));
    json::write(&o)
}

fn print_diff(c: &mut Ctx, ch: &[Change]) {
    for x in ch {
        if let Some(o) = &x.old {
            say!(c, "  - {o}");
        }
        say!(c, "  + {}", x.new);
    }
}

fn yes(c: &mut Ctx, prompt: &str) -> bool {
    matches!(
        c.ask(prompt)
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("y" | "yes")
    )
}

/// The whole interactive flow (start screen, aspects, summary, optional save).
pub fn run_fit(
    c: &mut Ctx,
    aspects: &[Aspect],
    start: PersonalSettings,
    hrir: &Path,
    no_save: bool,
) -> Result<bool, String> {
    guard_not_hrtf_sink(c.sink_name.as_deref(), &c.node_name)?;
    for w in c.warnings.clone() {
        say!(c, "WARNING: the node would reject your hrtf.toml: {w}");
    }
    let mut eff: Vec<Aspect> = aspects.to_vec();
    if eff.contains(&Aspect::UpmixSynth) {
        let why = if !c.rs.upmix {
            Some("upmix = false in the config")
        } else if c.rs.mode == UpmixMode::Passthrough {
            Some("upmix_mode = \"passthrough\" in the config")
        } else {
            None
        };
        if let Some(w) = why {
            say!(
                c,
                "Skipping upmix_synth: {w}, so the xfade/bank choice would not be used."
            );
            eff.retain(|a| *a != Aspect::UpmixSynth);
        }
    }
    let aspects = &eff[..];
    if aspects.is_empty() {
        say!(c, "Nothing to fit.");
        return Ok(true);
    }
    if !start_screen(c, aspects) {
        say!(c, "Quit: nothing was changed.");
        return Ok(true);
    }
    let (res, p, synth) = match run_session(c, aspects, start)? {
        Outcome::Quit => {
            say!(c);
            say!(c, "Quit: nothing was changed.");
            return Ok(true);
        }
        Outcome::Done(r, p, s) => (r, p, s),
    };
    say!(c);
    say!(
        c,
        "{:<18} {:>8} {:>8} {:>7}",
        "aspect",
        "default",
        "chosen",
        "trials"
    );
    for r in &res {
        say!(
            c,
            "{:<18} {:>8} {:>8} {:>7}",
            r.aspect.key(),
            r.default,
            r.chosen,
            r.trials
        );
    }
    // D-191: only values that differ from what the config resolves to now are written.
    let (now_p, now_synth) = current_values(&c.config);
    let pairs: Vec<(String, String)> = toml_pairs(&p, synth, aspects)
        .into_iter()
        .zip(aspects)
        .filter(|(_, a)| match a {
            Aspect::UpmixSynth => synth != now_synth,
            _ => {
                let (new, old) = (p.get(a.key()), now_p.get(a.key()));
                match (new, old) {
                    (Some(n), Some(o)) => (n - o).abs() > 1e-9,
                    _ => true,
                }
            }
        })
        .map(|(kv, _)| kv)
        .collect();
    say!(c);
    if pairs.is_empty() {
        say!(
            c,
            "No changes: your current settings already match the result."
        );
    } else {
        say!(c, "Settings ([render] in hrtf.toml):");
        for (k, v) in &pairs {
            say!(c, "  {k} = {v}");
        }
    }
    if let Some(dir) = c.state_dir.clone() {
        let path = dir.join("fit-result.json");
        let body = result_json(c, &res, &p, synth, hrir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(&path, body + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
        say!(c, "Saved a copy to {}", path.display());
    }
    if pairs.is_empty() {
        return Ok(true);
    }
    if no_save {
        say!(c, "--no-save: the config was not touched.");
        return Ok(true);
    }
    let cfg = c.config.clone();
    if !yes(
        c,
        &format!("Save these settings to {} [render]? [y/N] ", cfg.display()),
    ) {
        say!(c, "Not saved; the config is unchanged.");
        return Ok(true);
    }
    match apply_to_config(&cfg, &pairs, false, &c.date.replace('-', "")) {
        Applied::NoChange => say!(c, "The config already has these values; nothing to do."),
        Applied::Written {
            changes,
            backup,
            target,
        } => {
            if let Some(b) = backup {
                say!(c, "Backup: {}", b.display());
            }
            say!(c, "Changes to {}:", target.display());
            print_diff(c, &changes);
            say!(c, "Restart the game (or the hrtf-linux node) to use the new settings; there is no hot reload.");
        }
        Applied::Manual(why) => manual_notice(c, &cfg, &why, &pairs),
    }
    Ok(true)
}

/// The config was NOT changed: tell why and print the lines to paste by hand.
fn manual_notice(c: &mut Ctx, cfg: &Path, why: &str, pairs: &[(String, String)]) {
    say!(c, "I did not change {}: {why}.", cfg.display());
    say!(
        c,
        "Add or replace these lines in its [render] section by hand:"
    );
    for (k, v) in pairs {
        say!(c, "  {k} = {v}");
    }
}

/// `hrtfctl fit --reset`.
pub fn run_reset(c: &mut Ctx) -> Result<bool, String> {
    let text = match std::fs::read_to_string(&c.config) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", c.config.display())),
    };
    let preview = match plan_merge(&text, &reset_pairs(), true) {
        Ok((_, p)) => p,
        Err(why) => {
            let cfg = c.config.clone();
            manual_notice(c, &cfg, &why, &reset_pairs());
            return Ok(true);
        }
    };
    if preview.is_empty() {
        say!(
            c,
            "{} has no fitted values; already at defaults.",
            c.config.display()
        );
        return Ok(true);
    }
    say!(c, "Reset would change {}:", c.config.display());
    print_diff(c, &preview);
    let cfg = c.config.clone();
    if !yes(c, "Restore the defaults (a backup is made first)? [y/N] ") {
        say!(c, "Not changed.");
        return Ok(true);
    }
    match apply_to_config(&cfg, &reset_pairs(), true, &c.date.replace('-', "")) {
        Applied::Written {
            changes, backup, ..
        } => {
            if let Some(b) = backup {
                say!(c, "Backup: {}", b.display());
            }
            say!(
                c,
                "Restored defaults ({} line(s)). Restart the game/node to apply.",
                changes.len()
            );
        }
        Applied::NoChange => say!(c, "Nothing to change."),
        Applied::Manual(why) => manual_notice(c, &cfg, &why, &reset_pairs()),
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------
// CLI entry
// ---------------------------------------------------------------------------------------

fn env_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var(var)
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(fallback))
        })
}

pub fn run(argv: &[String]) -> Result<bool, CliError> {
    let mut no_save = false;
    let mut reset = false;
    let mut rest = Vec::new();
    for a in argv {
        match a.as_str() {
            "--no-save" => no_save = true,
            "--reset" => reset = true,
            _ => rest.push(a.clone()),
        }
    }
    let a = Args::parse(&rest, &["answers", "config", "aspects", "hrir"])?;
    if let Some(p) = a.positional.first() {
        return Err(CliError::Usage(format!("fit: unexpected argument '{p}'")));
    }
    if reset && no_save {
        return Err(CliError::Usage(
            "--reset and --no-save cannot be combined".into(),
        ));
    }
    let aspects = match a.get("aspects") {
        Some(s) => parse_aspects(s)?,
        None => Aspect::ALL.to_vec(),
    };
    let config = match a.get("config") {
        Some(p) => PathBuf::from(p),
        None => env_dir("XDG_CONFIG_HOME", ".config")
            .ok_or_else(|| CliError::Fail("neither XDG_CONFIG_HOME nor HOME is set".into()))?
            .join("hrtf-linux/hrtf.toml"),
    };
    let input: Box<dyn Input> = match a.get("answers") {
        Some(l) => Box::new(ScriptInput::parse(l)),
        None => {
            if !std::io::stdin().is_terminal() {
                return Err(CliError::Fail(
                    "hrtfctl fit is interactive: run it in a terminal (or script it with --answers 1,2,s,...)".into(),
                ));
            }
            Box::new(StdinInput)
        }
    };
    let date = today();
    let mut ctx = Ctx {
        out: Box::new(std::io::stdout()),
        input,
        player: Box::new(PwCat),
        engine: None,
        tmp: PathBuf::new(),
        config: config.clone(),
        state_dir: env_dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("hrtf-linux")),
        sink: None,
        sink_name: None,
        node_name: "hrtf.sink".into(),
        rs: RenderSettings::default(),
        warnings: Vec::new(),
        seed: 0,
        date,
    };
    if reset {
        return run_reset(&mut ctx).map_err(CliError::Fail);
    }
    let nv = read_node_view(&config)?;
    let mut start = nv.personal;
    for asp in &aspects {
        if let Some((_, _, d)) = asp.range() {
            let _ = start.set(asp.key(), d);
        }
    }
    let hrir = match a.get("hrir") {
        Some(p) => PathBuf::from(p),
        None => nv.hrir.clone().unwrap_or_else(hrtf_core::default_hrir_path),
    };
    ctx.engine = Some(Engine::new(&hrir, nv.rs.clone())?);
    ctx.rs = nv.rs;
    ctx.node_name = nv.node_name;
    ctx.warnings = nv.problems;
    ctx.seed = if a.get("answers").is_some() {
        0x00f1_7ed5
    } else {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9, |d| d.as_nanos() as u64)
            ^ ((std::process::id() as u64) << 32)
    };
    let (desc, name) = default_sink_info();
    ctx.sink = desc;
    ctx.sink_name = name;
    let rt = std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CliError::Fail(
                "XDG_RUNTIME_DIR is not set (needed for the temporary test files)".into(),
            )
        })?;
    ctx.tmp = PathBuf::from(rt).join("hrtf-fit");
    let _ = std::fs::remove_dir_all(&ctx.tmp);
    std::fs::create_dir_all(&ctx.tmp).map_err(|e| format!("{}: {e}", ctx.tmp.display()))?;
    let res = run_fit(&mut ctx, &aspects, start, &hrir, no_save);
    let _ = std::fs::remove_dir_all(&ctx.tmp);
    res.map_err(CliError::Fail)
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn cont(a: Aspect) -> ContSearch {
        let (lo, hi, d) = a.range().unwrap();
        ContSearch::new(lo, hi, d)
    }

    #[test]
    fn t1_same_keeps_default() {
        let mut s = cont(Aspect::ItdScale);
        assert_eq!(s.pair(), Some((0.8, 1.2)));
        s.answer(Pick::Same);
        assert!(s.done());
        assert_eq!((s.chosen(), s.trials()), (1.0, 1));
    }

    #[test]
    fn full_path_extremes_midpoint_default() {
        let mut s = cont(Aspect::ItdScale);
        s.answer(Pick::Y); // 1.2 wins
        assert_eq!(s.pair(), Some((1.2, 1.1)));
        s.answer(Pick::Y); // midpoint wins
        assert_eq!(s.pair(), Some((1.1, 1.0)));
        s.answer(Pick::X); // beats default once ...
        assert!(!s.done() && s.reverse_order());
        assert_eq!(s.pair(), Some((1.1, 1.0)));
        s.answer(Pick::X); // ... and again in the opposite order
        assert!(s.done());
        assert_eq!((s.chosen(), s.trials()), (1.1, 4));
    }

    #[test]
    fn t3_default_or_same_gives_default() {
        for p in [Pick::Y, Pick::Same] {
            let mut s = cont(Aspect::ItdScale);
            s.answer(Pick::X); // 0.8
            assert_eq!(s.pair(), Some((0.8, 0.9)));
            s.answer(Pick::X); // keep 0.8
            assert_eq!(s.pair(), Some((0.8, 1.0)));
            s.answer(p);
            assert!(s.done());
            assert_eq!((s.chosen(), s.trials()), (1.0, 3));
        }
        // Wins the first confirmation but not the second: default.
        for p in [Pick::Y, Pick::Same] {
            let mut s = cont(Aspect::ItdScale);
            s.answer(Pick::X);
            s.answer(Pick::X);
            s.answer(Pick::X);
            s.answer(p);
            assert_eq!((s.chosen(), s.trials()), (1.0, 4));
        }
    }

    /// D-190: a mild consistent lean survives a 'same' at T3 if the swapped order agrees.
    #[test]
    fn lean_same_at_t3_adopts_candidate_when_swapped_order_agrees() {
        for t3b in [Pick::Same, Pick::X] {
            let mut s = cont(Aspect::PinnaStrength);
            s.answer(Pick::X); // 0.3 beats 1.0
            s.answer(Pick::Y); // 0.65 beats 0.3
            assert_eq!(s.pair(), Some((0.65, 1.0)));
            s.answer(Pick::Same); // acceptable
            assert!(!s.done() && s.reverse_order());
            s.answer(t3b);
            assert!(s.done());
            assert_eq!((s.chosen(), s.trials()), (0.65, 4));
        }
        // Default better in either order -> default.
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X);
        s.answer(Pick::Y);
        s.answer(Pick::Same);
        s.answer(Pick::Y);
        assert_eq!((s.chosen(), s.trials()), (1.0, 4));
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X);
        s.answer(Pick::Y);
        s.answer(Pick::Y);
        assert_eq!((s.chosen(), s.trials()), (1.0, 3));
        // Candidate wins T3a, 's' in the swapped order: still strict -> default.
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X);
        s.answer(Pick::Y);
        s.answer(Pick::X);
        s.answer(Pick::Same);
        assert_eq!((s.chosen(), s.trials()), (1.0, 4));
        // Other aspects: itd 1.1 after 1.2 -> 1.1 beaten at the midpoint stage.
        let mut s = cont(Aspect::ItdScale);
        s.answer(Pick::Y); // 1.2
        s.answer(Pick::Y); // 1.1 beats 1.2
        s.answer(Pick::Same);
        s.answer(Pick::Same);
        assert_eq!((s.chosen(), s.trials()), (1.1, 4));
    }

    /// Without a lean (the extreme won T2, or T2 was 'same') a 'same' at T3 keeps the default.
    #[test]
    fn no_lean_same_at_t3_keeps_default() {
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X); // 0.3
        s.answer(Pick::X); // 0.3 beats 0.65
        s.answer(Pick::Same);
        assert_eq!((s.chosen(), s.trials()), (1.0, 3));
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X);
        s.answer(Pick::Same); // keeps 0.65 (nearer default), no lean
        assert_eq!(s.pair(), Some((0.65, 1.0)));
        s.answer(Pick::Same);
        assert_eq!((s.chosen(), s.trials()), (1.0, 3));
    }

    /// The move-size guard (<= half the range) rejects a far candidate even with a lean.
    #[test]
    fn lean_far_candidate_keeps_default() {
        let mut s = ContSearch::new(0.0, 10.0, 5.0);
        s.answer(Pick::X); // 0.0
        s.answer(Pick::Y); // 2.5 beats 0.0
        s.best = 0.0; // force a candidate 5 away from a default 5 with range 10 ...
        s.def = 9.0; // ... now 9 away: more than half the range
        s.cur = Some((0.0, 9.0));
        s.answer(Pick::Same);
        assert_eq!(s.chosen(), 9.0);
    }

    #[test]
    fn t2_same_prefers_midpoint() {
        let mut s = cont(Aspect::ItdScale);
        s.answer(Pick::X);
        s.answer(Pick::Same);
        assert_eq!(s.pair(), Some((0.9, 1.0)));
    }

    #[test]
    fn strength_default_is_high_extreme() {
        let mut s = cont(Aspect::PinnaStrength);
        assert_eq!(s.pair(), Some((0.3, 1.0)));
        s.answer(Pick::Y); // default wins at once
        assert!(s.done());
        assert_eq!((s.chosen(), s.trials()), (1.0, 1));
        let mut s = cont(Aspect::PinnaStrength);
        s.answer(Pick::X);
        assert_eq!(s.pair(), Some((0.3, 0.65)));
        s.answer(Pick::Y);
        assert_eq!(s.pair(), Some((0.65, 1.0)));
        s.answer(Pick::X);
        s.answer(Pick::X);
        assert_eq!((s.chosen(), s.trials()), (0.65, 4));
    }

    #[test]
    fn freq_scale_edges() {
        let mut s = cont(Aspect::PinnaFreqScale);
        assert_eq!(s.pair(), Some((0.88, 1.2)));
        s.answer(Pick::X);
        assert_eq!(s.pair(), Some((0.88, 0.94)));
        s.answer(Pick::X);
        s.answer(Pick::X);
        s.answer(Pick::X);
        s.answer(Pick::X);
        assert_eq!(s.chosen(), 0.88);
    }

    #[test]
    fn synth_search() {
        let mut s = Search::new(Aspect::UpmixSynth);
        assert_eq!(s.pair(), Some((1.0, 0.0)));
        assert!(!s.reverse_order());
        s.answer(Pick::X);
        assert!(s.reverse_order() && s.pair().is_some());
        s.answer(Pick::X);
        assert!(s.pair().is_none());
        assert!(matches!(&s, Search::Synth(x) if x.chosen == UpmixSynth::Bank));
        for p in [Pick::Y, Pick::Same] {
            // lost or tied in the first order, or in the second: bin
            let mut s = Search::new(Aspect::UpmixSynth);
            s.answer(p);
            assert!(s.pair().is_none());
            assert!(matches!(&s, Search::Synth(x) if x.chosen == UpmixSynth::default()));
            let mut s = Search::new(Aspect::UpmixSynth);
            s.answer(Pick::X);
            s.answer(p);
            assert!(matches!(&s, Search::Synth(x) if x.chosen == UpmixSynth::default()));
        }
    }

    #[test]
    fn answer_parsing() {
        assert_eq!(parse_answer(" 1 "), Some(Answer::One));
        assert_eq!(parse_answer("2"), Some(Answer::Two));
        assert_eq!(parse_answer("S"), Some(Answer::Same));
        assert_eq!(parse_answer("r"), Some(Answer::Replay));
        assert_eq!(parse_answer("Q"), Some(Answer::Quit));
        assert_eq!(parse_answer("3"), None);
        assert_eq!(parse_answer(""), None);
        assert_eq!(
            parse_aspects("pinna_strength,itd_scale").unwrap(),
            vec![Aspect::ItdScale, Aspect::PinnaStrength]
        );
        assert!(parse_aspects("nope").is_err());
    }

    #[test]
    fn level_matching() {
        let mut a = stim_steps();
        let mut b = stim_sweep();
        scale(&mut b, 0.1);
        level_match(&mut a, &mut b);
        assert!((20.0 * (rms(&a) / rms(&b)).log10()).abs() < 1e-3);
        assert!(peak(&a) <= PEAK_LIMIT + 1e-6 && peak(&b) <= PEAK_LIMIT + 1e-6);
        // Unlimited case lands on the target RMS.
        let mut c = stim_sweep();
        let mut d = stim_sweep();
        scale(&mut c, 0.2);
        level_match(&mut c, &mut d);
        let want = 10f64.powf(TARGET_RMS_DB / 20.0);
        assert!((rms(&c) - want).abs() / want < 0.02 || peak(&c) >= PEAK_LIMIT * 0.99);
    }

    const CFG: &str = "# my config\n[node]\nblock = 128\n\n[render]\nupmix = true  # keep\n# itd_scale = 1.0\nitd_scale = 1.05  # old fit\nlfe_gain_db = -6.0\n\n[routing]\nx = 1\n";

    fn kv() -> Vec<(String, String)> {
        vec![
            ("itd_scale".into(), "1.1".into()),
            ("upmix_synth".into(), "\"bank\"".into()),
        ]
    }

    #[test]
    fn merge_preserves_and_is_idempotent() {
        let (out, ch) = merge_render(CFG, &kv(), false);
        assert_eq!(ch.len(), 2);
        assert!(out.contains("# my config\n[node]\nblock = 128"));
        assert!(out.contains("upmix = true  # keep"));
        assert!(out.contains("# itd_scale = 1.0\n"));
        assert!(out.contains("itd_scale = 1.1  # old fit\n"));
        assert!(out.contains("lfe_gain_db = -6.0\nupmix_synth = \"bank\"\n\n[routing]\nx = 1\n"));
        let (out2, ch2) = merge_render(&out, &kv(), false);
        assert_eq!(out2, out);
        assert!(ch2.is_empty());
    }

    #[test]
    fn merge_creates_section_and_only_existing() {
        let (out, ch) = merge_render("[node]\nblock = 64\n", &kv(), false);
        assert_eq!(
            out,
            "[node]\nblock = 64\n\n[render]\nitd_scale = 1.1\nupmix_synth = \"bank\"\n"
        );
        assert_eq!(ch.len(), 2);
        let (o2, c2) = merge_render("[render]\nitd_scale = 1.3\n", &kv(), true);
        assert_eq!(o2, "[render]\nitd_scale = 1.1\n");
        assert_eq!(c2.len(), 1);
        let (_, c3) = merge_render("", &kv(), false);
        assert_eq!(c3.len(), 2);
    }

    fn tdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hrtf-fit-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn apply_backup_and_noop() {
        let d = tdir("apply");
        let p = d.join("hrtf.toml");
        std::fs::write(&p, CFG).unwrap();
        let Applied::Written {
            changes, backup, ..
        } = apply_to_config(&p, &kv(), false, "20261108")
        else {
            panic!("expected a write")
        };
        assert_eq!(changes.len(), 2);
        let bak = backup.unwrap();
        assert!(bak.ends_with("hrtf.toml.bak-fit-20261108"));
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), CFG);
        // Second run: nothing to change, no new backup.
        assert!(matches!(
            apply_to_config(&p, &kv(), false, "20261108"),
            Applied::NoChange
        ));
        assert!(!d.join("hrtf.toml.bak-fit-20261108-2").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[derive(Clone, Default)]
    struct Calls(Rc<RefCell<Vec<String>>>);
    struct FakePlayer(Calls);
    impl Player for FakePlayer {
        fn play(&mut self, path: &Path) -> Result<(), String> {
            assert!(path.exists());
            self.0
                 .0
                .borrow_mut()
                .push(path.file_name().unwrap().to_string_lossy().to_string());
            Ok(())
        }
        fn pause(&mut self, _ms: u64) {}
    }
    struct Sink(Rc<RefCell<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn ctx(d: &Path, answers: &str, with_engine: bool) -> (Ctx, Calls, Rc<RefCell<Vec<u8>>>) {
        let calls = Calls::default();
        let buf = Rc::new(RefCell::new(Vec::new()));
        let tmp = d.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let c = Ctx {
            out: Box::new(Sink(buf.clone())),
            input: Box::new(ScriptInput::parse(answers)),
            player: Box::new(FakePlayer(calls.clone())),
            engine: with_engine.then(|| {
                Engine::new(&hrtf_core::default_hrir_path(), RenderSettings::default()).unwrap()
            }),
            tmp,
            config: d.join("hrtf.toml"),
            state_dir: Some(d.join("state")),
            sink: Some("Test Headphones".into()),
            sink_name: Some("alsa_output.test".into()),
            node_name: "hrtf.sink".into(),
            rs: RenderSettings::default(),
            warnings: Vec::new(),
            seed: 0x00f1_7ed5,
            date: "2026-11-08".into(),
        };
        (c, calls, buf)
    }

    #[test]
    fn reset_needs_confirmation() {
        let d = tdir("reset");
        let (mut c, _, _) = ctx(&d, "n", false);
        std::fs::write(
            &c.config,
            "[render]\nitd_scale = 1.1\npinna_strength = 0.5\nupmix = true\n",
        )
        .unwrap();
        run_reset(&mut c).unwrap();
        assert!(std::fs::read_to_string(&c.config)
            .unwrap()
            .contains("itd_scale = 1.1"));
        assert!(!d.join("hrtf.toml.bak-fit-20261108").exists());
        let (mut c, _, _) = ctx(&d, "y", false);
        run_reset(&mut c).unwrap();
        let t = std::fs::read_to_string(&c.config).unwrap();
        assert!(t.contains("itd_scale = 1.0\npinna_strength = 1.0\nupmix = true"));
        assert!(d.join("hrtf.toml.bak-fit-20261108").exists());
        // Idempotent: second reset finds nothing.
        let (mut c, _, buf) = ctx(&d, "y", false);
        run_reset(&mut c).unwrap();
        assert!(String::from_utf8_lossy(&buf.borrow()).contains("already at defaults"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 's' at T1 of every aspect is independent of the A/B order.
    #[test]
    fn scripted_all_same_keeps_defaults_and_no_write_without_y() {
        let d = tdir("same");
        let (mut c, calls, buf) = ctx(&d, "s,s,s,s", true);
        std::fs::write(&c.config, CFG).unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&c.config).unwrap(),
            CFG,
            "no 'y' -> no write"
        );
        assert_eq!(calls.0.borrow().len(), 8); // 4 trials x (A, B)
        let out = String::from_utf8_lossy(&buf.borrow()).to_string();
        assert!(out.contains("Not saved"));
        let j = std::fs::read_to_string(d.join("state/fit-result.json")).unwrap();
        assert!(j.contains("\"output\":\"Test Headphones\"") || j.contains("Test Headphones"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_save_never_writes_config() {
        let d = tdir("nosave");
        let (mut c, _, _) = ctx(&d, "s,s,s,s,y", true);
        std::fs::write(&c.config, CFG).unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            true,
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&c.config).unwrap(), CFG);
        assert!(!d.join("hrtf.toml.bak-fit-20261108").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn quit_changes_nothing_and_bad_script_errors() {
        let d = tdir("quit");
        let (mut c, _, _) = ctx(&d, "q", true);
        std::fs::write(&c.config, CFG).unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&c.config).unwrap(), CFG);
        assert!(!d.join("state/fit-result.json").exists());
        let (mut c, _, _) = ctx(&d, "x", true);
        assert!(run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false
        )
        .is_err());
        let (mut c, _, _) = ctx(&d, "s,s", true);
        assert!(run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false
        )
        .is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Pure replay of the session's search + A/B order logic with a scripted listener.
    /// `listener(aspect, x, y, x_first)` -> answer. Returns the answers given and the chosen
    /// value per aspect (synth: 0 default (xfade), 1 bank).
    fn simulate(
        aspects: &[Aspect],
        seed: u64,
        mut listener: impl FnMut(Aspect, f64, f64, bool) -> Answer,
    ) -> (Vec<Answer>, Vec<f64>) {
        let mut rng = Rng(seed | 1);
        let mut prev = false;
        let (mut answers, mut chosen) = (Vec::new(), Vec::new());
        for &a in aspects {
            let mut s = Search::new(a);
            while let Some((x, y)) = s.pair() {
                let xf = next_order(&mut rng, &s, prev);
                prev = xf;
                let ans = listener(a, x, y, xf);
                answers.push(ans);
                s.answer(to_pick(ans, xf));
            }
            chosen.push(match &s {
                Search::Cont(c) => c.chosen(),
                Search::Synth(x) => (x.chosen == UpmixSynth::Bank) as u8 as f64,
            });
        }
        (answers, chosen)
    }

    /// A listener who answers 'same' whenever the first answer was not 's' in a trial of a
    /// fresh aspect, or 1/2 for T1 and 's' afterwards, must not drift off the defaults.
    #[test]
    fn position_bias_then_same_stays_default() {
        for seed in 1..300u64 {
            for fixed in [Answer::One, Answer::Two] {
                let mut n = 0;
                let (_, ch) = simulate(&Aspect::ALL, seed, |_, _, _, _| {
                    n += 1;
                    if n % 2 == 1 {
                        fixed
                    } else {
                        Answer::Same
                    }
                });
                // Everything is either default or (with a coincidental lean) a mild step,
                // never an extreme.
                for (c, d) in ch.iter().zip(defaults()) {
                    assert!((c - d).abs() <= 0.35 + 1e-9, "seed {seed} {fixed:?} {ch:?}");
                }
            }
        }
    }

    fn defaults() -> Vec<f64> {
        vec![1.0, 1.0, 1.0, 0.0]
    }

    #[test]
    fn position_bias_never_moves_a_knob() {
        for seed in 1..300u64 {
            for fixed in [Answer::One, Answer::Two] {
                let (_, ch) = simulate(&Aspect::ALL, seed, |_, _, _, _| fixed);
                assert_eq!(ch, defaults(), "seed {seed} always {fixed:?}");
            }
        }
    }

    #[test]
    fn random_answers_move_knobs_rarely_report() {
        let (mut moved, mut total) = (0, 0);
        let mut lr = Rng(77);
        for seed in 1..2000u64 {
            let (_, ch) = simulate(&Aspect::ALL, seed, |_, _, _, _| {
                if lr.next() >> 40 & 1 == 0 {
                    Answer::One
                } else {
                    Answer::Two
                }
            });
            for (c, d) in ch.iter().zip(defaults()) {
                total += 1;
                moved += ((c - d).abs() > 1e-9) as u32;
            }
        }
        let frac = moved as f64 / total as f64;
        println!(
            "random answers moved a knob in {:.1}% of aspect runs",
            frac * 100.0
        );
        assert!(frac < 0.30, "{frac}");
    }

    #[test]
    fn consistent_listener_reaches_values_in_any_order() {
        for seed in 1..50u64 {
            let (_, ch) = simulate(&Aspect::ALL, seed, |a, x, y, xf| {
                let want_x = if a == Aspect::PinnaStrength {
                    x < y
                } else {
                    x > y
                };
                if want_x == xf {
                    Answer::One
                } else {
                    Answer::Two
                }
            });
            assert_eq!(ch, vec![1.2, 1.2, 0.3, 1.0], "seed {seed}");
        }
    }

    /// The owner's first real run (2026-11-08, fit-result.json): everything default except a
    /// consistent lean to pinna_strength 0.65. Only that key is offered and written.
    #[test]
    fn owner_log_regression_pinna_strength_lean() {
        let d = tdir("ownerlog");
        let rank = |v: f64| match v {
            v if same(v, 1.0) => 3.0,
            v if same(v, 0.9) || same(v, 1.1) => 2.0,
            v if same(v, 0.8) || same(v, 1.2) => 1.0,
            _ => 0.0,
        };
        let (answers, ch) = simulate(&Aspect::ALL, 0x00f1_7ed5, |a, x, y, xf| {
            let pick_x = match a {
                Aspect::UpmixSynth => None,
                Aspect::PinnaStrength => {
                    if same(x, 0.65) && same(y, 1.0) {
                        None
                    } else {
                        let s = |v: f64| {
                            if same(v, 0.65) {
                                2.0
                            } else if same(v, 0.3) {
                                1.0
                            } else {
                                0.0
                            }
                        };
                        Some(s(x) > s(y))
                    }
                }
                Aspect::ItdScale => Some(rank(x) > rank(y)),
                Aspect::PinnaFreqScale => {
                    let r = |v: f64| if same(v, 0.88) { 0.0 } else { rank(v) };
                    Some(r(x) > r(y))
                }
            };
            match pick_x {
                None => Answer::Same,
                Some(px) => {
                    if px == xf {
                        Answer::One
                    } else {
                        Answer::Two
                    }
                }
            }
        });
        assert_eq!(ch, vec![1.0, 1.0, 0.65, 0.0]);
        let mut script: Vec<&str> = answers
            .iter()
            .map(|a| match a {
                Answer::One => "1",
                Answer::Two => "2",
                _ => "s",
            })
            .collect();
        script.push("y");
        let (mut c, _, buf) = ctx(&d, &script.join(","), true);
        std::fs::write(&c.config, "[render]\nupmix = true\n").unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        let out = String::from_utf8_lossy(&buf.borrow()).to_string();
        assert!(out.contains("  pinna_strength = 0.65"), "{out}");
        assert!(out.contains("Save these settings"), "{out}");
        assert!(!out.contains("No changes"), "{out}");
        let t = std::fs::read_to_string(&c.config).unwrap();
        assert_eq!(t, "[render]\nupmix = true\npinna_strength = 0.65\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every aspect ends at its current value: no prompt, no backup, no config write.
    #[test]
    fn no_op_result_does_not_ask_or_write() {
        let d = tdir("noop");
        // 'y' stays unread; explicit default-valued keys already match.
        let (mut c, _, buf) = ctx(&d, "s,s,s,s,y", true);
        let cfg = "[render]\nupmix = true\nitd_scale = 1.0\n";
        std::fs::write(&c.config, cfg).unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        let out = String::from_utf8_lossy(&buf.borrow()).to_string();
        assert!(
            out.contains("No changes: your current settings already match the result."),
            "{out}"
        );
        assert!(
            !out.contains("Save these settings") && !out.contains("Not saved"),
            "{out}"
        );
        assert_eq!(std::fs::read_to_string(&c.config).unwrap(), cfg);
        assert!(!d.join("hrtf.toml.bak-fit-20261108").exists());
        assert!(d.join("state/fit-result.json").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A config that differs from the result gets only the differing keys.
    #[test]
    fn only_differing_keys_are_written() {
        let d = tdir("diffonly");
        let (mut c, _, buf) = ctx(&d, "s,s,s,s,y", true);
        std::fs::write(&c.config, "[render]\nitd_scale = 1.1\nupmix = true\n").unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        let t = std::fs::read_to_string(&c.config).unwrap();
        assert_eq!(t, "[render]\nitd_scale = 1.0\nupmix = true\n");
        assert!(d.join("hrtf.toml.bak-fit-20261108").exists());
        let out = String::from_utf8_lossy(&buf.borrow()).to_string();
        assert!(
            out.contains("  itd_scale = 1.0") && !out.contains("pinna_strength ="),
            "{out}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// End to end (real renders, fake player) with a consistent listener; the written
    /// file must parse with the node's own config parser.
    #[test]
    fn end_to_end_scripted_toml_lines() {
        let d = tdir("e2e");
        let (answers, _) = simulate(&Aspect::ALL, 0x00f1_7ed5, |a, x, y, xf| {
            let want_x = if a == Aspect::PinnaStrength {
                x < y
            } else {
                x > y
            };
            if want_x == xf {
                Answer::One
            } else {
                Answer::Two
            }
        });
        let mut script: Vec<&str> = answers
            .iter()
            .map(|a| if *a == Answer::One { "1" } else { "2" })
            .collect();
        script.push("y");
        let (mut c, calls, buf) = ctx(&d, &script.join(","), true);
        std::fs::write(&c.config, "[render]\nupmix = true\n").unwrap();
        run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            &hrtf_core::default_hrir_path(),
            false,
        )
        .unwrap();
        let t = std::fs::read_to_string(&c.config).unwrap();
        assert!(t.contains("itd_scale = 1.2\n"), "{t}");
        assert!(t.contains("pinna_freq_scale = 1.2\n"), "{t}");
        assert!(t.contains("pinna_strength = 0.3\n"), "{t}");
        assert!(t.contains("upmix_synth = \"bank\"\n"), "{t}");
        assert!(t.contains("upmix = true\n"));
        let node = hrtf_pw::config::NodeConfig::parse(&t, &d).expect("node parser accepts it");
        assert_eq!(node.itd_scale, 1.2);
        assert_eq!(node.pinna.freq_scale, 1.2);
        assert_eq!(node.pinna.strength, 0.3);
        assert_eq!(node.upmix_synth, UpmixSynth::Bank);
        assert!(d.join("hrtf.toml.bak-fit-20261108").exists());
        assert!(calls.0.borrow().len() >= 2 * 4);
        let out = String::from_utf8_lossy(&buf.borrow()).to_string();
        assert!(out.contains("itd_scale = 1.2") && out.contains("Restart the game"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hrtf_sink_guard() {
        let (desc, name) = parse_inspect(
            "id 52, type PipeWire:Interface:Node\n  * node.description = \"HRTF Spatial Audio\"\n    node.name = \"hrtf.sink\"\n    node.nick = \"x\"\n",
        );
        assert_eq!(desc.as_deref(), Some("HRTF Spatial Audio"));
        assert_eq!(name.as_deref(), Some("hrtf.sink"));
        assert!(guard_not_hrtf_sink(name.as_deref(), "hrtf.sink")
            .unwrap_err()
            .contains("hrtfctl off"));
        assert!(guard_not_hrtf_sink(Some("alsa_output.x"), "hrtf.sink").is_ok());
        assert!(guard_not_hrtf_sink(None, "hrtf.sink").is_ok());
        let d = tdir("guard");
        let (mut c, calls, _) = ctx(&d, "s", false);
        c.sink_name = Some("hrtf.sink".into());
        assert!(run_fit(
            &mut c,
            &Aspect::ALL,
            PersonalSettings::default(),
            Path::new("x"),
            true
        )
        .is_err());
        assert!(calls.0.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn synth_skipped_without_upmix() {
        for mutate in [0, 1] {
            let d = tdir("skip");
            let (mut c, calls, buf) = ctx(&d, "s,s,s", true);
            if mutate == 0 {
                c.rs.upmix = false;
            } else {
                c.rs.mode = UpmixMode::Passthrough;
            }
            run_fit(
                &mut c,
                &Aspect::ALL,
                PersonalSettings::default(),
                Path::new("x"),
                true,
            )
            .unwrap();
            assert_eq!(calls.0.borrow().len(), 6); // 3 aspects only
            let out = String::from_utf8_lossy(&buf.borrow()).to_string();
            assert!(out.contains("Skipping upmix_synth"));
            assert!(!out.contains("bank removes"));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn node_view_matches_node_parser() {
        let good = [
            "",
            "[render]\nupmix = false\nupmix_mode = \"passthrough\"\nlf_crossover_hz = 0\nlfe_gain_db = -3\nitd_scale = 1.1\npinna_strength = 0.5\npan_center = 0.8\n[node]\nblock = 64\nname = \"my.sink\"\n",
            "[headphone]\ntype = \"closed\"\n[render]\nroom_amount_db = -20.0\npinna_freq_scale = 0.9\n",
            "[render]\nroom = \"light\"\nupmix_synth = \"bank\"\n[routing]\nx = 1\n",
        ];
        let bad = [
            "[render]\nbogus = 1\n",
            "[render]\nitd_scale = 5.0\n",
            "[node]\nblock = 100\n",
            "[render]\nroom_amount_db = -20.0\n",
            "[headphone]\ntype = \"huge\"\n",
            "[node]\nname = \"a b\"\n",
        ];
        let base = Path::new(".");
        for t in good {
            let n =
                hrtf_pw::config::NodeConfig::parse(t, base).unwrap_or_else(|e| panic!("{t}: {e}"));
            let v = parse_node_view(t, base);
            assert!(v.problems.is_empty(), "{t}: {:?}", v.problems);
            assert_eq!(v.rs.upmix, n.upmix, "{t}");
            assert_eq!(v.rs.mode, n.upmix_mode, "{t}");
            assert_eq!(v.rs.lf_crossover_hz, n.lf_crossover_hz, "{t}");
            assert_eq!(v.rs.lfe_gain_db, n.lfe_gain_db, "{t}");
            assert_eq!(v.rs.block, n.block, "{t}");
            assert_eq!(v.rs.pan_center, n.pan_center, "{t}");
            assert_eq!(v.node_name, n.name, "{t}");
            assert_eq!(v.personal, n.personal(), "{t}");
            assert_eq!(v.rs.room, n.room_params().unwrap(), "{t}");
        }
        for t in bad {
            assert!(hrtf_pw::config::NodeConfig::parse(t, base).is_err(), "{t}");
            assert!(!parse_node_view(t, base).problems.is_empty(), "{t}");
        }
    }

    const ADVERSARIAL: &[&str] = &[
        "render = { upmix = true }\n",
        "render.upmix = true\n",
        "[render]\n\"itd_scale\" = 1.0\n",
        "[render]\nupmix = true\n[render]\nx = 1\n",
        "[render]\nlist = [\n 1,\n 2,\n]\n",
        "[\"render\"]\nupmix = true\n",
        "[render.sub]\nx = 1\n",
        "[[render]]\nx = 1\n",
        "[render]\nmulti = \"\"\"\na\nb\"\"\"\n",
        "[render]\nitd_scale = 1.0 # c\n[node]\nblock = 64\n",
        "[render] # trailing\nupmix = true",
        "[ render ]\nupmix = true\n",
        "not toml at all [[[",
        "",
    ];

    #[test]
    fn adversarial_merges_never_produce_invalid_output() {
        let mut manual = 0;
        for t in ADVERSARIAL {
            for only in [false, true] {
                match plan_merge(t, &kv(), only) {
                    Err(_) => manual += 1,
                    Ok((out, _)) => {
                        let tab: toml::Table = out.parse().unwrap_or_else(|e| panic!("{t:?}: {e}"));
                        if !only {
                            let r = tab["render"].as_table().unwrap();
                            assert_eq!(r["itd_scale"].as_float(), Some(1.1), "{t:?}");
                            assert_eq!(r["upmix_synth"].as_str(), Some("bank"), "{t:?}");
                        }
                    }
                }
            }
        }
        for t in &ADVERSARIAL[..9] {
            assert!(
                plan_merge(t, &kv(), false).is_err(),
                "{t:?} must take the manual path"
            );
        }
        assert!(manual >= 18);
    }

    #[test]
    fn backups_are_rotated_to_five() {
        let d = tdir("rot");
        let p = d.join("hrtf.toml");
        std::fs::write(&p, "[render]\nitd_scale = 1.0\n").unwrap();
        for i in 0..8 {
            let kv = vec![("itd_scale".to_string(), format!("1.{}", i + 1))];
            let ymd = format!("202611{:02}", i + 1);
            assert!(matches!(
                apply_to_config(&p, &kv, false, &ymd),
                Applied::Written { .. }
            ));
        }
        let mut names: Vec<String> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".bak-fit-"))
            .collect();
        names.sort();
        assert_eq!(names.len(), 5, "{names:?}");
        assert!(
            names[4].ends_with("20261108") && names[0].ends_with("20261104"),
            "{names:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn symlink_readonly_and_mode() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let d = tdir("link");
        std::fs::create_dir_all(d.join("real")).unwrap();
        let real = d.join("real/hrtf.toml");
        std::fs::write(&real, CFG).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = d.join("hrtf.toml");
        symlink(&real, &link).unwrap();
        let r = apply_to_config(&link, &kv(), false, "20261108");
        assert!(matches!(r, Applied::Written { .. }), "{r:?}");
        assert!(
            link.symlink_metadata().unwrap().file_type().is_symlink(),
            "link kept"
        );
        assert!(std::fs::read_to_string(&real)
            .unwrap()
            .contains("itd_scale = 1.1"));
        assert_eq!(
            std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(
            std::fs::read_to_string(d.join("hrtf.toml.bak-fit-20261108")).unwrap(),
            CFG
        );
        // read-only target: manual path, unchanged
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o440)).unwrap();
        let before = std::fs::read_to_string(&real).unwrap();
        let kv2 = vec![("itd_scale".to_string(), "0.9".to_string())];
        assert!(matches!(
            apply_to_config(&link, &kv2, false, "20261109"),
            Applied::Manual(_)
        ));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), before);
        // dangling symlink
        let dl = d.join("dangling.toml");
        symlink(d.join("nowhere"), &dl).unwrap();
        assert!(matches!(
            apply_to_config(&dl, &kv2, false, "20261109"),
            Applied::Manual(_)
        ));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_723), (2024, 1, 1));
    }
}
