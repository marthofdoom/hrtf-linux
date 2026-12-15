//! Stereo -> binaural upmix PROTOTYPE (M1), zero added latency.
//!
//! The analysis runs on the same `2B` overlap-save frame spectra the convolution uses,
//! so nothing is delayed: the gains for block k are computed from (smoothed) statistics
//! that include block k itself, and applied to block k.
//!
//! # Model (per band, per block)
//! `x = (L, R)` is modelled as one amplitude-panned direct source plus ambience of equal
//! power in both channels: `C = Ps g gᵀ + Pa I`. The principal eigenvector of the smoothed
//! 2x2 covariance `C` is then exactly the panning vector `g` (ambience does not bias it),
//! and `λ1 - λ2` is the direct power. Per band:
//! * `g = (cos φ, sin φ)` from the eigenvector; pan angle `φ ∈ [0, π/2]`.
//! * direct fraction `f = (λ1 - λ2) / λ1`; direct weight `w = f^direct_exponent`, scaled
//!   to 0 as the dominant component becomes anti-phase (anti-phase = ambience).
//! * azimuth `θ = width · h(t)`, `t = 1 - 4φ/π` the pan position (hard left -> +1, centre -> 0,
//!   hard right -> -1) and `h(t) = t·(c + (1 - c)·t²)` the pan image law (D-240, [`pan_image`],
//!   `c = pan_center`, default 0.5): slope `c` at the centre (c = 0.5 is the stereophonic law of
//!   sines for a ±90° pair there, so a mild level pan stays a mild offset), `h(±1) = ±1` (hard
//!   pans reach ±width as before). `c = 1` is the pre-D-240 law `θ = width · t` (the
//!   constant-power pan law inverted as an azimuth), bit-identical. Front hemisphere only.
//!
//! Per bin (band values linearly interpolated between band centres):
//! * projection `p = gᵀx`, mono direct signal `s = w·p`, ambience
//!   `a = x - (1 - α)·g·p` (the orthogonal residual is always ambience; a share `α` of
//!   the g-component stays in the ambience).
//!
//! # Level-preserving split (D-021, finding H2)
//! The g-component `p` is rendered TWICE: `w·p` at the grid direction θ and `α·(g_L, g_R)·p`
//! by the ambience pair. With unit-power calibrated sources whose ear responses are the
//! 2-vectors `d` (direct, at θ) and `a = g_L v_L + g_R v_R` (ambience), the rendered
//! power of `p` is `|p|²·(w²D + α²A + 2wαC)`, `D = ‖d‖²`, `A = ‖a‖²`, `C = Re⟨d, a⟩`
//! (pink-weighted broadband cross-powers, precomputed per grid source: flat across bins,
//! D-021). We choose
//! `w²D + α²A + 2wαC = w²D + (1 - w²)A`, i.e.
//! `α = (-wC + sqrt(w²C² + (1 - w²)A²)) / A`:
//! * `C = 0` (incoherent renderings, typical above ~1.5 kHz): `α = sqrt(1 - w²)`, the
//!   power-complementary law the reviewer proposed;
//! * `C = A` (coherent, e.g. a source at 90° vs ambience at 110° in the mid band):
//!   `α = 1 - w`, the amplitude-complementary M1 law. Neither fixed law is level-neutral
//!   in general: measured +1.2 dB (power law, hard-left source, DAR +5 dB) and -3 dB
//!   (amplitude law at mid w, incoherent band).
//!
//! Under the direct+diffuse model (`x = g s0 + n`, `w² = Ps/(Ps+Pa)`) the total output is
//! then exactly `Ps + 2Pa` = plain playback, the `A - 1` terms of the g- and the
//! orthogonal component cancelling. `C < 0` is clamped to 0 and α to [0, 1], so α = 0 at
//! w = 1 (a single panned source stays an exact convolution).
//! * `s` is panned between the two bracketing fixed virtual sources of a grid
//!   (every `grid_step_deg`, nearest HRIR measurement at elevation 0) with amplitude
//!   weights `(1-m, m)`, `m = μ²(3-2μ)` (smoothstep of the in-cell position μ: zero
//!   slope at the grid points, D-032), normalised by `sqrt((1-m)² + m² + 2m(1-m)ρ̄)`, `ρ̄` the
//!   neighbours' pink-weighted coherence (0.6-0.9 for 5° KEMAR steps): broadband
//!   power-preserving, flat across bins (an off-grid stationary source is still an exact
//!   LTI convolution), identity on the grid. Per band it is between amplitude and power
//!   panning: the mild >2 kHz comb of panning between two delayed HRIRs remains.
//! * `a_L`, `a_R` go to fixed virtual sources at `±ambient_azimuth_deg`, times `ambient_gain`.
//!
//! # Level calibration (D-018)
//! Every virtual source's HRIR pair gets one scalar so its total two-ear pink power
//! (20 Hz-20 kHz, through the DF EQ) equals its feed's power: the direct grid sources are
//! calibrated for a coherent (single panned) source — plain playback of `g·s` puts
//! `|s|²` into the two ears in total — and the ambience sources for uncorrelated feeds
//! (`a_L` alone -> `|a_L|²`, all of it in the left ear on plain playback).
//!
//! # Why this is consistent with overlap-save, and what is approximate
//! Gains are applied to the input-block spectrum ONCE, when it enters a grid source's
//! FDL; HRIR partitions are never modified, and older FDL entries keep the gains they
//! were rendered with (like sound already emitted from a moving source). So each grid
//! source is an exact LTI convolution of its (time-varying) feed. The single
//! approximation: a per-bin gain on a rectangular `2B` frame is a circular filter, so
//! where gains vary ACROSS FREQUENCY within one block, a little time-domain aliasing
//! lands in the kept half of the output. It vanishes when gains are flat across bins
//! (one panned source: then the path is bit-for-bit the plain convolution), is kept
//! small by linear interpolation between band centres (no steps across bins), and
//! time-variation is kept small by one-pole smoothing of the covariances. Measured in
//! `tests/upmix.rs` (moving-pan sine discontinuity, click pre-echo) and `evidence/`.
//! That aliasing, and the per-block gain switch across all partitions, are the block-edge
//! "crackle" on dense content (D-140). The default `UpmixSynth::Xfade` synthesis
//! (`process_xf`, D-200) applies the same per-bin gains to consistent frames whose gains
//! crossfade over each block (removes the switch; the aliasing is reduced by the junction
//! match before the DF EQ, D-202). The opt-in `UpmixSynth::Bank` synthesis (`synthesise`)
//! avoids both with a causal time-domain band bank and per-sample crossfaded gains, at the
//! costs documented in D-140 (CPU, mixtures).
//!
//! # Gaming bias
//! Covariance smoothing is power-weighted, so a loud onset (footstep, shot) dominates
//! the statistics in the very block it arrives (fast attack) while steady low-level
//! content changes estimates slowly (low jitter, no wandering). `band_coupling` pulls
//! each band toward the broadband estimate so one source's bands do not scatter.
//!
//! Real-time contract as in [`crate::conv`]: no allocation/locks/syscalls/panics after `new`.

use crate::conv::{mac_fdl, BlockFft, ConvError, Fdl, FilterPair, Spectrum};
use crate::sofa::HrirSet;

/// Q of the `bank` synthesis low-pass sections (critically damped; 0.707 measured +0.42 dB on
/// the DAR sweep, 4th order +level and worse mixtures, D-140).
const SYN_Q: f64 = 0.5;
/// Ambient-share dead-zone (amplitude), see `build_feeds`.
const ALPHA_DEAD: f32 = 0.01;
/// Upmix v2 classifier: narrowest bandwidth (Hz) a band's classification statistics are
/// taken over (narrow bands are widened symmetrically; analysis only, gains stay per
/// band). In Hz, not bins: the noise of the statistics on uncorrelated content depends
/// on the time x bandwidth product, which is then independent of B.
const KEEP_MIN_HZ: f64 = 2500.0;
/// Upmix v2 classifier: fewest effective frames (power-weighted, see `classify`) a band's
/// smoothed statistics must average before they count. A single 2B frame of ANY content
/// looks fully coherent (|C|² = P_L P_R); below this only the onset rule acts, and only
/// toward keep (D-070).
const KEEP_MIN_FRAMES: f64 = 2.0;
/// Upmix v2 classifier: fewest effective frames before the statistics may move a band's
/// keep target back to relocation. With 2-3 frames the noise model (R/N) is not yet
/// valid and a fresh binaural burst's Im falls under the floor (measured: bursts relocated
/// from their second block); low confidence falls toward passthrough (D-070).
const KEEP_DECIDE_FRAMES: f64 = 6.0;
/// Upmix v2 classifier: lowest bin frequency (Hz) entering the classifier statistics.
/// Below it the stereo LF split (250 Hz, D-019) passes L/R through anyway, the
/// engine input is strongly high-passed, and 2B frames hold few independent looks
/// at such slow content (measured: bins 0-1 dominated the anti-phase noise).
const KEEP_LO_HZ: f64 = 300.0;
/// Upmix v2 split law: assumed pink-weighted correlation ρ between the kept rendering and
/// the HRTF rendering of the same band content (measured 0.06-0.07 for pans / beds, ~0.2
/// for binaural content; `render::tests::partial_split_level_probe`). The HRTF share is
/// `a_p = -√w ρ + sqrt(w ρ² + 1 - w)` so that `w + a_p² + 2 √w a_p ρ = 1` (cf. D-021);
/// ρ = 0 would be plain power complementarity (+0.9 dB measured at w = 0.5 on binaural
/// content). w = 0 and w = 1 are exact (a_p = 1 and 0).
const KEEP_SPLIT_RHO: f32 = 0.12;
/// Upmix v2 classifier: overlap factor R: on uncorrelated content the power-weighted mean
/// of |C_k|²/(P_L P_R) over N_eff effective frames is R/N_eff (independent frames: 1/N;
/// the 50 %-overlapping 2B frames are correlated). Measured on white noise: 1.43 (B=128),
/// 1.36-1.46 over B = 64..256 (D-070).
const KEEP_NOISE_R: f64 = 1.42;
/// Upmix v2 classifier: significance ramp (noise standard deviations) of the non-real and
/// of the coherent part. Measured on uncorrelated white noise: z p99 2.2-3.6, max 5.7.
const KEEP_Z_LO: f64 = 3.0;
const KEEP_Z_HI: f64 = 5.0;
/// Upmix v2 classifier onset rule: a band's block power this many dB over its smoothed
/// history starts the onset share (full at twice this). Onsets may switch the keep weight
/// in one block (the new content dominates the band) and a fresh frame that is not
/// real-positive is kept (D-070).
const KEEP_ONSET_DB: f64 = 6.0;
/// Upmix v2 classifier onset rule: a fresh frame whose non-real share is at most this is
/// provably panned (a pan's fresh frame has Im = 0 to rounding) and relocates at once. Not
/// the purity ramp: one frame of a binaural source can look 0.2-0.3 real (measured: 14 % of
/// a B = 64 binaural burst relocated with 0.3).
const KEEP_FRESH_PAN_Q: f64 = 0.1;
/// Upmix v2 classifier one-channel onset (D-080, `one_channel`): least dominance (dB) of
/// the louder channel in the fresh block, largest fall (dB) of the quieter one, and the
/// significance (noise standard deviations) of a non-real part beyond what the quieter
/// channel's older content explains.
const KEEP_ONE_DOM_DB: f64 = 6.0;
const KEEP_ONE_FALL_DB: f64 = 10.0;
const KEEP_ONE_Z: f64 = 3.0;
/// Upmix v2 classifier raw-mute rule (D-180, `Upmixer::mute_window`): in the first
/// `KEEP_MUTE_WIN_MS` after an onset of one channel's low band (4th-order Butterworth
/// low-pass at `KEEP_MUTE_LP_HZ`; onset = a `KEEP_MUTE_SUB`-sample sub-window
/// `KEEP_MUTE_JUMP_DB` over that channel's recent level), the other channel's low band (minus
/// its in-phase copy of the louder one) holds at least `KEEP_MUTE_WIN_DB` less energy: the
/// new content is a hard pan, whatever the quieter channel
/// holds (its reverb has barely started, ERs, a bed). A head's far ear is never that far down
/// at low frequencies (KEMAR, all 710 directions: <= 12.8 dB at 1 kHz, 9.3 dB at 700 Hz,
/// 1/3 octave), and it arrives within the window (ITD <= 0.8 ms); measured, KEMAR binaural
/// onsets with reverb reach 17.6 dB in the window (ITD race, frame alignment), hence the
/// 20 dB gate (D-186). Time-domain, so the window does not grow with B (a 2B frame
/// at B = 256 is 10.7 ms: a reverb with no pre-delay fills it). `KEEP_MUTE_LF_SHARE`: the
/// louder channel's low band must hold >= this share of its broadband energy in the window
/// (narrowband 1.25 kHz content still holds 2.7 % at 800 Hz; what keeps narrowband 1-2 kHz
/// binaural bursts out is the 20 dB window gate and the 10 % frame-range share, D-186:
/// `probe_narrowband_mute` 0 of 864 KEMAR cases per fc and B; 600 Hz was tried and lost
/// pink gunshots at B = 256 to this 1 % share).
const KEEP_MUTE_DB: f64 = 18.0;
const KEEP_MUTE_LP_HZ: f64 = 800.0;
/// Biquad Qs of the raw-mute window low-pass (4th-order Butterworth).
const KEEP_MUTE_LP_Q: [f64; 2] = [0.5412, 1.3066];
const KEEP_MUTE_SUB: usize = 16;
const KEEP_MUTE_WIN_MS: f64 = 3.0;
const KEEP_MUTE_JUMP_DB: f64 = 12.0;
/// Sub-windows the onset detection sums (3 x 16 samples ~ 1 ms).
const KEEP_MUTE_DET: usize = 3;
const KEEP_MUTE_LF_SHARE: f64 = 0.01;
/// Least RAW low-band dominance (dB, before the in-phase removal) of a raw-mute verdict: a
/// centred / mono low band (L ~ R) is all "in-phase" and would read as infinite dominance
/// while another, simultaneous source gives the frame its dominance (Opus review r14).
const KEEP_MUTE_RAW_DB: f64 = 6.0;
/// Least window dominance (dB) of a raw-mute window verdict (D-186): KEMAR binaural onsets
/// with reverb reach 17.6 dB in the 3 ms window (az 145 el -30, B = 256; 16.1 at B = 64),
/// i.e. the first 18 dB gate had 0.4 dB margin.
const KEEP_MUTE_WIN_DB: f64 = 20.0;
/// Window gate at B >= 256 (coordinator decision, D-186): worst KEMAR binaural window 18.7 dB
/// there, so 22 dB keeps a >= 3 dB margin (fail toward kept).
const KEEP_MUTE_WIN_DB_B256: f64 = 22.0;
/// Least share of the louder channel's classifier-bin power in the frame-mute range (300-1000
/// Hz) for a frame-mute verdict: frame leakage of narrowband 1.25-2 kHz content (where a far
/// ear can be 17-21 dB down) reached > 1 % and confirmed false mutes (r14 probe, 2 kHz: 24 of
/// 864 KEMAR cases at B = 128); pink content holds ~27 %, white ~3 % (white then relies on
/// the window).
const KEEP_MUTE_FRAME_SHARE: f64 = 0.1;
/// Frame-mute run (D-180 (a), `classify`): the frame-mute range ends at `KEEP_MUTE_HZ`
/// (classifier bins 300-1000 Hz); the onset block needs `KEEP_MUTE_DB` there, every
/// following block `KEEP_MUTE_CONT_DB`, and the run must span `KEEP_MUTE_SPAN_MS` (onset
/// block included, >= 2 blocks). KEMAR binaural onsets, every direction, 3 sub-block offsets,
/// 3 sources, dry and reverberant: largest run minimum over the confirming span 10.5 / 9.0 /
/// 9.6 dB at B = 64 / 128 / 256 (`probe_bin_run`; at B = 64 three blocks would reach 17.1).
const KEEP_MUTE_HZ: f64 = 1000.0;
const KEEP_MUTE_CONT_DB: f64 = 14.0;
const KEEP_MUTE_SPAN_MS: f64 = 5.0;
/// Time constant (ms) of the per-channel low-band level the onset jump is measured against.
const KEEP_MUTE_LEVEL_MS: f64 = 10.0;
/// Upmix v2 classifier slow raw mute (D-195, `SlowMute`): smoothly rising content (speech
/// syllables, 30-50 ms attacks) never meets the D-180 onset tests, and a hard-panned voice with
/// its own stereo reverb was kept (the reverb of a sustained harmonic is a coherent component
/// with random phase: the steady statistics read it as non-real). The direct sound leads its
/// reverb, so while a sound rises the quiet channel of a hard pan holds little. The
/// `mute_window` low bands (800 Hz) are summed in chunks of `KEEP_SLOW_CHUNK_MS`; a chunk is
/// RISING when the sum of it and the previous chunk (~5.3 ms, smooths a voice's pitch-period
/// ripple) is >= `KEEP_SLOW_RISE_DB` over the pair `KEEP_SLOW_LAG` chunks earlier and not
/// below the previous pair, and the chunk is no fast jump (`KEEP_MUTE_JUMP_DB` over the
/// previous one: fast onsets and their decays stay with D-180). Rising chunks of one louder
/// channel are accumulated (factor `KEEP_SLOW_LAMBDA` per rising chunk, otherwise a
/// `KEEP_SLOW_TAU_MS` decay; reset when the louder channel changes). Verdict (a hard pan of
/// that channel): >= `KEEP_SLOW_MIN_N` effective rising chunks, >= `KEEP_MUTE_RAW_DB` raw
/// dominance, >= `KEEP_SLOW_LF_SHARE` of the louder channel's broadband energy in its low band,
/// the spectral spread `KEEP_SLOW_SPREAD`, and the onset-weighted dominance of the louder low
/// band over the other one minus its (capped) in-phase copy (`inphase_residual`) >=
/// `KEEP_SLOW_DB`. Measured (KEMAR, all 710 directions, 2 synthetic voices, pink syllables,
/// 1/3-octave noise 450-1120 Hz, each dry and with a diffuse reverb at DRR +6 / 0 dB): largest
/// binaural onset-weighted dominance 13.0 dB (550 Hz narrowband, zenith, DRR 0: a reverb notch in
/// one channel), voices <= 12.6 dB: >= 4 dB margin (`probe_kemar_slow_margin`). A far ear is
/// never that far down below 1 kHz on average over a spread spectrum, and a smooth rise has no
/// ITD race. Rate independent (ms). ~25 flops per sample pair (one more biquad per channel).
const KEEP_SLOW_CHUNK_MS: f64 = 2.667;
const KEEP_SLOW_LAG: usize = 8;
/// Chunk ring of `SlowMute` (two-chunk sums back to `KEEP_SLOW_LAG` + 1).
const SLOW_RING: usize = KEEP_SLOW_LAG + 2;
const KEEP_SLOW_RISE_DB: f64 = 6.0;
/// 0.8 / 3 chunks (first build): reverberant narrowband binaural content reached 16.7 dB (few
/// degrees of freedom); 0.9 / 4 with the spread test: 13.0 dB.
const KEEP_SLOW_LAMBDA: f64 = 0.9;
const KEEP_SLOW_TAU_MS: f64 = 500.0;
const KEEP_SLOW_MIN_N: f64 = 4.0;
/// 16 dB had a 3.0 dB margin; 17 dB costs little (hard-pan + reverb set mean kept 0.055 /
/// 0.060 / 0.049 -> 0.059 / 0.064 / 0.053 at B = 64 / 128 / 256).
const KEEP_SLOW_DB: f64 = 17.0;
const KEEP_SLOW_LF_SHARE: f64 = 0.1;
/// Spectral spread of a slow-mute verdict: the louder channel's accumulated low band must hold
/// at least this share both below and above a 2nd-order `KEEP_SLOW_SPLIT_HZ` low-pass of it
/// (only spread content qualifies: a narrowband source excludes itself). Without it,
/// 1/3-octave binaural noise at 850 Hz (rear, low elevations: a narrow deep far-ear minimum)
/// reached 16.7 dB and fired; with 0.1, 680-700 Hz still reached 15.1 dB.
const KEEP_SLOW_SPREAD: f64 = 0.2;
const KEEP_SLOW_SPLIT_HZ: f64 = 400.0;
/// A band follows a slow-mute verdict while its smoothed power is louder in the verdict's
/// channel by at least this (dB).
const KEEP_SLOW_BAND_DB: f64 = 3.0;
/// Upmix v2 classifier: consecutive blocks whose raw frame is real-positive (non-real share
/// <= `KEEP_FRESH_PAN_Q`) after which a band relocates whatever its smoothed history says
/// (D-081: a continuing pan after a louder kept event).
const KEEP_REAL_RUN: u32 = 3;
/// Upmix v2: full-swing time (ms) of the keep weight outside onsets (slew limit, finding 4).
/// 30 ms: <= 0.18 per block up to B = 256 at 48 kHz (no step > 0.2 outside onsets). A
/// per-block step of 0.18 at every B (6 blocks per swing) was tried for Stage 1.3 (D-183):
/// partial cells of binaural shots + reverb 5.9 / 6.5 % -> 1.4 / 3.0 % at B = 64 / 128, but at
/// B = 64 the slew is what smooths noisy per-block band evidence: lateral binaural steps
/// over a bed kept 0.92 -> 0.82, hard-pan steps 8 flips; rejected.
const KEEP_SLEW_MS: f64 = 30.0;
/// Upmix v2 classifier: a band below this share of the loudest band's power (-40 dB)
/// holds its keep weight (nothing audible to decide; its statistics are leakage).
const KEEP_EMPTY: f64 = 1e-4;

/// Setup-time model of the rendered virtual sources (implemented by
/// `render::Calibrator`): level calibration and pink-weighted cross-power between sources.
pub trait SourceModel {
    /// Gain for measurement `m` given the plain-playback ear amplitudes `dir` of a
    /// unit-power feed (D-018).
    fn gain(&mut self, m: usize, dir: [f64; 2]) -> Result<f64, ConvError>;
    /// `Re Σ_ear v_a conj(v_b)`, `v = gain · HRIR · DF EQ` of the two sources,
    /// pink-weighted over 20 Hz-20 kHz (one number).
    fn pink_cross(&mut self, a: (usize, f64), b: (usize, f64)) -> Result<f64, ConvError>;
    /// Gain of the kept (passthrough) path, channel c -> ear c delayed by `delay` samples,
    /// such that its pink power equals plain playback (D-016). Upmix v2, D-035.
    fn keep_gain(&mut self, delay: usize) -> Result<f64, ConvError>;
}

/// Upmix parameters. Every field is documented with its effect; defaults are a
/// starting point for listening tests, not tuned values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpmixParams {
    /// Number of bark-spaced analysis bands (fewer at small block sizes: each band
    /// needs at least one bin). Default 8: measured trade-off (evidence/m1-*.md): 20
    /// narrow bands give noisier per-band estimates, i.e. gains that vary more across
    /// bins, i.e. more time-domain aliasing (click pre-echo -21..-30 dB vs -34..-55 dB
    /// at 8 bands), with no gain in separating band-disjoint sources.
    pub num_bands: usize,
    /// Time constant of the one-pole covariance smoothing, ms. Larger = steadier
    /// directions, slower to follow quiet changes (loud onsets still win immediately).
    /// Default 20 ms. 0 = no smoothing.
    pub smoothing_ms: f64,
    /// 0..1: blend of each band's normalised covariance toward the broadband one.
    /// 0 = fully independent bands, 1 = one broadband estimate (zero aliasing, but all
    /// simultaneous sources collapse to the dominant direction; >= 0.75 already loses a
    /// band-disjoint second source). Default 0.5.
    pub band_coupling: f64,
    /// Exponent on the direct fraction f (0..1). 0.5 = power-correct; smaller = more
    /// content treated as direct (precise sources), larger = more ambience. Default 0.5.
    pub direct_exponent: f64,
    /// Azimuth a hard-panned source is placed at, degrees (0 < width <= 90). Default 90.
    pub width_deg: f64,
    /// Pan image law, centre slope `c` in (0, 1] (D-240, [`pan_image`]): a pan position `t`
    /// (-1 hard right .. +1 hard left, linear in the constant-power pan angle) is rendered at
    /// azimuth `width_deg · t·(c + (1 - c)·t²)`. Default 0.5: near the centre the azimuth is
    /// half the pre-D-240 one (3.3 instead of 6.6 deg per dB of level difference; the
    /// stereophonic law of sines of a ±90° pair), so the rendered interaural cues of a mild pan
    /// are about what its level difference implies; hard pans are unchanged. 1.0 = the
    /// pre-D-240 law (azimuth linear in the pan angle), bit-identical. Estimator, classifier,
    /// level calibration method and cost are the same for every value.
    pub pan_center: f64,
    /// Spacing of the fixed direct-source grid across [-width, +width]. Default 5
    /// (the native MIT KEMAR horizontal resolution).
    pub grid_step_deg: f64,
    /// Ambience virtual sources at ±this azimuth. Default 110.
    pub ambient_azimuth_deg: f64,
    /// Linear gain of the ambience sources ON TOP of the level calibration. Default 1.0
    /// (ambience as loud as on plain playback; D-018). M1 had 0.7 without calibration.
    pub ambient_gain: f64,
    /// Onset rule (round 3): when a block's fresh broadband analysis power exceeds the
    /// smoothed history by more than this (dB), that block's band estimates are blended
    /// toward the broadband one (flat gains across bins: no circular time-domain aliasing
    /// of the onset into the samples before it). 0 = off. See [`UpmixParams::onset_ramp_db`].
    pub onset_db: f64,
    /// Width of the blend ramp above `onset_db` (dB): coupling goes from `band_coupling`
    /// at `onset_db` to 1 (fully broadband) at `onset_db + onset_ramp_db`. Continuous,
    /// so the rule does not toggle between blocks. Must be > 0 when `onset_db` > 0.
    pub onset_ramp_db: f64,
    /// Upmix v2 mode (D-028, D-035). `Auto` (default): only content whose inter-channel
    /// cross-spectrum is real-positive (coincident amplitude panning, or uncorrelated
    /// ambience) is relocated; coherent content with an inter-channel time/phase offset
    /// (binaural, spaced-mic, delay-panned, matrix, anti-phase) passes through L->left,
    /// R->right. `Relocate`: the pre-v2 upmix, bit-identical. `Passthrough`: plain playback.
    pub mode: UpmixMode,
    /// Auto mode: time constant (ms) of the one-pole smoothing of the classifier statistics
    /// (per-bin L·R*, |L|², |R|²; per-band powers). Power-weighted like the covariance
    /// smoothing. Longer = more significance for a weak coherent part under a bed (the
    /// quadratic statistic's significance grows ~linearly with the averaged frames); onsets
    /// do not wait for it (classifier onset rule, D-070). Default 100 (Stage 1: 50).
    pub keep_smoothing_ms: f64,
    /// Auto mode: effect-size ramp on the non-real coherence
    /// `ν = sqrt(max(⟨(Im C/n)²⟩ - f², 0)) + max(-⟨Re C/n⟩ - f, 0)` (C the smoothed per-bin
    /// L·R*, n = sqrt(P_L P_R) per bin, ⟨⟩ power-weighted band means, f = the incoherent
    /// noise floor sqrt(R (1 - γ²) / (2 N_eff)), γ² the debiased coherence): keep
    /// evidence ramps from 0 at `keep_im_lo` to 1 at `keep_im_hi`. Amplitude panning: ν = 0
    /// exactly. Uncorrelated noise: ν ≤ 0.15 (p99, 6-bin bands) and not significant.
    /// Defaults 0.08 / 0.15 (D-070; Stage 1 used a rectified sum, 0.25 / 0.40).
    pub keep_im_lo: f64,
    pub keep_im_hi: f64,
    /// Auto mode: non-real share of the COHERENT part, `q = ν / (|⟨Re C/n⟩| + ν_im)`
    /// (independent of the direct-to-reverb ratio). Keep evidence is multiplied by a ramp
    /// from `keep_purity_lo` to `keep_purity_hi`, so a band whose coherent content is
    /// mostly real-positive (panned) vetoes passthrough. Defaults 0.30 / 0.45.
    pub keep_purity_lo: f64,
    pub keep_purity_hi: f64,
    /// Auto mode: Schmitt-trigger hysteresis (0..0.5) of the per-band keep target: it
    /// switches to keep at evidence >= 0.5 + h and back at <= 0.5 - h; the weight then
    /// slews toward the binary target (full swing 30 ms, one block at onsets). Default 0.2.
    pub keep_hysteresis: f64,
    /// Auto mode, 0..1: share of the broadband evidence a band WITHOUT significant coherent
    /// content of its own takes over (a band with it decides itself, so a pan in one band
    /// is never lifted by a binaural source in another). Default 1.
    pub keep_coupling: f64,
    /// Synthesis of the adaptive upmix (D-140, D-200). `Xfade` (default): the per-bin gains on
    /// consistent frames, crossfaded over each block (+ `junction_match`): in-band block-edge
    /// crackle mostly gone, location as `Bin`, 1.2-1.3x upmix CPU on dense content. `Bin`: per-bin
    /// gains on the overlap-save frame spectrum (the pre-D-200 default, bit-identical; crackles).
    /// `Bank` (opt-in): causal time-domain band bank with per-sample crossfaded gains: no
    /// block-edge crackle, but ~1.85x CPU on dense content and worse location on mixtures
    /// (class 5), see D-140.
    pub synth: UpmixSynth,
    /// Auto mode: slow raw mute (D-195, OPT-IN, default false): hard-panned smoothly rising
    /// content such as a voice with its own reverb is relocated. Off by default because a
    /// binaural sound on the voice's side during the verdict is relocated with it (Opus review
    /// r1, D-198: fails D-028). false = the Stage 1.3 classifier exactly.
    pub keep_slow_mute: bool,
    /// Junction match of the HRTF stage's output blocks before the DF EQ (D-202,
    /// `conv::SharedFir2::set_junction_match`): splices each block onto the previous one by
    /// the measured inter-block mismatch (3-sample fade, zero-DC lobe). `xfade` synthesis
    /// only (`bin` stays the shipped path; `bank` frames are consistent). Default true.
    pub junction_match: bool,
}

/// Upmix synthesis, see [`UpmixParams::synth`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpmixSynth {
    Bin,
    Bank,
    /// Per-bin gains on consistent frames (D-200): the per-bin law of `Bin`, applied to the
    /// zero-padded halves of each frame so every block's gains crossfade (raised cosine)
    /// from the previous block's; neighbouring overlap-save frames agree.
    #[default]
    Xfade,
}

impl UpmixSynth {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "bin" => Some(UpmixSynth::Bin),
            "bank" => Some(UpmixSynth::Bank),
            "xfade" => Some(UpmixSynth::Xfade),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            UpmixSynth::Bin => "bin",
            UpmixSynth::Bank => "bank",
            UpmixSynth::Xfade => "xfade",
        }
    }
}

/// Upmix v2 mode, see [`UpmixParams::mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpmixMode {
    #[default]
    Auto,
    Relocate,
    Passthrough,
}

impl UpmixMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(UpmixMode::Auto),
            "relocate" => Some(UpmixMode::Relocate),
            "passthrough" => Some(UpmixMode::Passthrough),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            UpmixMode::Auto => "auto",
            UpmixMode::Relocate => "relocate",
            UpmixMode::Passthrough => "passthrough",
        }
    }
}

impl Default for UpmixParams {
    fn default() -> Self {
        UpmixParams {
            num_bands: 8,
            smoothing_ms: 20.0,
            band_coupling: 0.5,
            direct_exponent: 0.5,
            width_deg: 90.0,
            pan_center: 0.5,
            grid_step_deg: 5.0,
            ambient_azimuth_deg: 110.0,
            ambient_gain: 1.0,
            onset_db: 3.0,
            onset_ramp_db: 3.0,
            mode: UpmixMode::Auto,
            keep_smoothing_ms: 100.0,
            keep_im_lo: 0.08,
            keep_im_hi: 0.15,
            keep_purity_lo: 0.3,
            keep_purity_hi: 0.45,
            keep_hysteresis: 0.2,
            keep_coupling: 1.0,
            synth: UpmixSynth::Xfade,
            keep_slow_mute: false,
            junction_match: true,
        }
    }
}

/// Standard-normal equivalent of `x = χ²_d / d` (Wilson-Hilferty cube-root transform).
#[inline]
fn wilson_hilferty(x: f64, d: f64) -> f64 {
    let v = 2.0 / (9.0 * d.max(1.0));
    (x.max(0.0).cbrt() - (1.0 - v)) / v.sqrt()
}

/// Per-range statistics of one block for the one-channel onset test (D-080, D-180, D-181),
/// all over the classifier bins (`kmag` > 0): raw power (L, R) and Re of the cross-spectrum,
/// smoothed power (L, R) before this block, raw power (L, R) of the previous block, raw power
/// (L, R), raw power (L, R) and sum Re C of the frame-mute range (broadband range: bins <
/// `KEEP_MUTE_HZ`; a band: itself), sum (Im C)², and sum / sum² of P_L,raw · P_R,hist and of P_R,raw · P_L,hist (the noise model).
#[derive(Clone, Copy, Default)]
struct OneStats {
    raw: [f64; 3],
    hist: [f64; 2],
    last: [f64; 2],
    lf: [f64; 2],
    lfc: f64,
    im2: f64,
    e: [f64; 2],
    e2: [f64; 2],
}

/// Result of [`one_channel`] for one range and block.
#[derive(Clone, Copy, Default)]
struct OneTest {
    /// D-080 / D-181 test passed.
    one: bool,
    /// ... with the older content taken from the previous block (a decaying tail, D-181).
    tail: bool,
    /// The louder channel rises >= `KEEP_ONSET_DB` over its history and dominates by >=
    /// `KEEP_ONE_DOM_DB` (precondition of both tests).
    onset: bool,
    /// Louder channel (0 = L).
    s: usize,
    /// Dominance (dB) of the louder channel in the frame-mute range (0 if that range holds
    /// < -30 dB of its power), D-180.
    mute_db: f64,
    /// Rise of the louder / quieter channel over its history (dB), sum (Im C)² over its
    /// noise model (diagnostics).
    rs: f64,
    rw: f64,
    x: f64,
}

/// One-channel onset tests (D-080, D-180, D-181).
/// * `one` (D-080, D-181): the louder channel rises >= `KEEP_ONSET_DB` over its history and
///   dominates by >= `KEEP_ONE_DOM_DB`; the quieter one holds older content (not empty, not
///   more than `KEEP_ONE_FALL_DB` under that content's level, taken as its smoothed history,
///   or its previous block when that fell more than `KEEP_ONE_FALL_DB` below it, so a
///   decaying reverb tail counts as older content), and the frame's non-real cross-spectrum is no more than that older content
///   explains: with new content in the louder channel only, Im C = Im(S·W_old*) has
///   E sum (Im C)² = ½ sum P_S P_W,old (chi-square, m = (sum)²/sum² effective bins;
///   `KEEP_ONE_Z` standard deviations; P_W,old = the per-bin history scaled to that level).
///   New coherent content in the quieter channel passes only if it is real-positive (a pan); a
///   binaural far ear adds a non-real part far above that; Re C must not be significantly
///   negative (std of sum Re C under the same model: sqrt(noise); 2 `KEEP_ONE_Z`, the tails of
///   few effective bins are heavy: measured -3.4 on a bed).
fn one_channel(o: &OneStats) -> OneTest {
    let db = |a: f64, b: f64| 10.0 * (a.max(1e-30) / b.max(1e-30)).log10();
    let (s, w) = if o.raw[0] >= o.raw[1] { (0, 1) } else { (1, 0) };
    let (rs, rw) = (db(o.raw[s], o.hist[s]), db(o.raw[w], o.hist[w]));
    // Older content level: the smoothed history, or the previous block when that fell more
    // than KEEP_ONE_FALL_DB below it (a decaying tail, which D-080 rejected; a stationary
    // bed fluctuates per block by several dB in narrow bands, where the history stays).
    let fall = 10f64.powf(-KEEP_ONE_FALL_DB / 10.0);
    let tail = o.last[w] < fall * o.hist[w];
    let old = if tail { o.last[w] } else { o.hist[w] };
    let scale = if o.hist[w] > 0.0 {
        old / o.hist[w]
    } else {
        0.0
    };
    let noise = 0.5 * o.e[s] * scale;
    let m = if o.e2[s] > 0.0 {
        o.e[s] * o.e[s] / o.e2[s]
    } else {
        0.0
    };
    let x = if noise > 0.0 {
        o.im2 / noise
    } else {
        f64::INFINITY
    };
    let dom = db(o.raw[s], o.raw[w]);
    let onset = rs >= KEEP_ONSET_DB && dom >= KEEP_ONE_DOM_DB && rs.is_finite() && rw.is_finite();
    let one = onset
        && db(o.raw[w], old) >= -KEEP_ONE_FALL_DB
        && old >= 1e-9 * o.raw[s]
        && o.raw[2] >= -2.0 * KEEP_ONE_Z * noise.sqrt()
        && m >= 1.0
        && x <= 1.0 + KEEP_ONE_Z * (2.0 / m).sqrt();
    // The quieter channel minus its in-phase (amplitude-panned) copy of the louder one: a
    // pan's own weak share (e.g. -21 dB for a linear pan at 75 deg) is not "content".
    let mute_db = if o.lf[s] >= KEEP_MUTE_FRAME_SHARE * o.raw[s]
        && db(o.lf[s], o.lf[w]) >= KEEP_MUTE_RAW_DB
    {
        db(o.lf[s], inphase_residual(o.lf[s], o.lf[w], o.lfc))
    } else {
        0.0
    };
    OneTest {
        one,
        tail,
        onset,
        s,
        mute_db: if mute_db.is_finite() { mute_db } else { 0.0 },
        rs,
        rw,
        x,
    }
}

/// Energy of `w - g s` with the in-phase gain g = clamp(c / es, 0, g_max) (c = <s, w>): the
/// weaker signal minus its real-positive (amplitude-panned) copy of the stronger one (D-180).
/// g_max = -15 dB: only a small pan share (a linear pan at 75 deg leaves -21 dB) is removed;
/// a binaural far ear's in-phase low-band part (~-10 dB) is not (D-186: uncapped, it raised a
/// KEMAR binaural window to 16.5 dB with the 600 Hz band).
#[inline]
fn inphase_residual(es: f64, ew: f64, c: f64) -> f64 {
    const G_MAX: f64 = 0.177_827_941; // 10^(-15/20)
    let r = if es > 0.0 && c > 0.0 {
        let g = (c / es).min(G_MAX);
        ew - 2.0 * g * c + g * g * es
    } else {
        ew
    };
    r.max(1e-12 * ew).max(1e-30)
}

/// Slow raw mute (D-195, see `KEEP_SLOW_DB`): onset-weighted low-band statistics of rising
/// chunks, fed per `KEEP_MUTE_SUB` sub-window by `Upmixer::mute_window`. No allocation.
#[derive(Clone, Copy)]
struct SlowMute {
    /// Sub-windows per chunk, sub-windows in the current chunk.
    chunk: u32,
    n: u32,
    /// Current chunk: low-band energy L, R, low-band cross L·R, broadband energy L, R.
    cur: [f64; 5],
    /// Low-band energy (L + R) of the last `SLOW_RING` chunks (ring), next slot.
    ring: [f64; SLOW_RING],
    pos: usize,
    /// Accumulated over rising chunks of louder channel `s`: louder / other low band, cross,
    /// louder broadband, effective count.
    acc: [f64; 5],
    s: usize,
    /// Per-chunk decay outside rising chunks (`KEEP_SLOW_TAU_MS`).
    dec: f64,
    /// Verdict (hard pan of channel `s`), its dominance (dB, diagnostics).
    mute: bool,
    db: f64,
    /// `KEEP_SLOW_SPLIT_HZ` low-pass of the low band (biquad [b0, b1, b2, a1, a2], DF2T state
    /// per channel), its energy in the current chunk (L, R) and accumulated (louder channel).
    lp: [f64; 5],
    z: [[f64; 2]; 2],
    cur_lo: [f64; 2],
    acc_lo: f64,
    /// Linear `KEEP_SLOW_RISE_DB`, `KEEP_MUTE_JUMP_DB`, `KEEP_SLOW_BAND_DB`; chunk length
    /// (samples).
    rise: f64,
    jump: f64,
    band: f64,
    len: f64,
}

impl SlowMute {
    fn new(sample_rate: f64) -> Self {
        let chunk = ((KEEP_SLOW_CHUNK_MS * 1e-3 * sample_rate / KEEP_MUTE_SUB as f64).round()
            as u32)
            .max(1);
        let len = (chunk as usize * KEEP_MUTE_SUB) as f64;
        SlowMute {
            chunk,
            n: 0,
            cur: [0.0; 5],
            ring: [0.0; SLOW_RING],
            pos: 0,
            acc: [0.0; 5],
            s: 0,
            dec: (-len / (KEEP_SLOW_TAU_MS * 1e-3 * sample_rate)).exp(),
            mute: false,
            db: 0.0,
            lp: {
                let w0 = 2.0 * std::f64::consts::PI * KEEP_SLOW_SPLIT_HZ / sample_rate;
                let (c, al) = (w0.cos(), w0.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2));
                let a0 = 1.0 + al;
                let b0 = 0.5 * (1.0 - c) / a0;
                [b0, 2.0 * b0, b0, -2.0 * c / a0, (1.0 - al) / a0]
            },
            z: [[0.0; 2]; 2],
            cur_lo: [0.0; 2],
            acc_lo: 0.0,
            rise: 10f64.powf(KEEP_SLOW_RISE_DB / 10.0),
            jump: 10f64.powf(KEEP_MUTE_JUMP_DB / 10.0),
            band: 10f64.powf(KEEP_SLOW_BAND_DB / 10.0),
            len,
        }
    }

    /// One low-band sample of channel `ch` through the split low-pass (energy accumulated).
    #[inline]
    fn split(&mut self, ch: usize, v: f64) {
        let (c, z) = (&self.lp, &mut self.z[ch]);
        let o = c[0] * v + z[0];
        z[0] = c[1] * v - c[3] * o + z[1];
        z[1] = c[2] * v - c[4] * o;
        self.cur_lo[ch] += o * o;
    }

    fn reset(&mut self) {
        (self.n, self.cur, self.ring, self.pos) = (0, [0.0; 5], [0.0; SLOW_RING], 0);
        (self.acc, self.s, self.mute, self.db) = ([0.0; 5], 0, false, 0.0);
        (self.z, self.cur_lo, self.acc_lo) = ([[0.0; 2]; 2], [0.0; 2], 0.0);
    }

    /// One sub-window: low-band energies `e`, low-band cross `x`, broadband energies `eb`.
    fn push(&mut self, e: [f64; 2], x: f64, eb: [f64; 2]) {
        for (c, v) in self.cur.iter_mut().zip([e[0], e[1], x, eb[0], eb[1]]) {
            *c += v;
        }
        self.n += 1;
        if self.n < self.chunk {
            return;
        }
        let c = std::mem::replace(&mut self.cur, [0.0; 5]);
        let lo = std::mem::replace(&mut self.cur_lo, [0.0; 2]);
        self.n = 0;
        for z in self.z.iter_mut() {
            if !(z[0].is_finite() && z[1].is_finite()) || z[0].abs() + z[1].abs() < 1e-30 {
                *z = [0.0; 2];
            }
        }
        let now = c[0] + c[1];
        let back = |k: usize| self.ring[(self.pos + SLOW_RING - k) % SLOW_RING];
        let (e1, e2) = (back(1), back(2));
        let old = back(KEEP_SLOW_LAG) + back(KEEP_SLOW_LAG + 1);
        self.ring[self.pos] = if now.is_finite() { now } else { 0.0 };
        self.pos = (self.pos + 1) % SLOW_RING;
        let (rise, jump) = (self.rise, self.jump);
        // Rising, on sums of two chunks (~5.3 ms: smooths the pitch-period ripple of a voice's
        // low band): >= KEEP_SLOW_RISE_DB over the pair KEEP_SLOW_LAG chunks earlier, not
        // falling since the previous pair, and the chunk no >= KEEP_MUTE_JUMP_DB jump over the
        // previous one. Any sound that rises (or starts and is sustained) contributes its first
        // ~20 ms after the jump chunk, a gunshot or footstep only the chunk after its onset (its
        // decay falls). What keeps binaural content out is not this filter but the verdict's
        // tests (dominance >= KEEP_SLOW_DB with KEEP_SLOW_MIN_N chunks, spread, shares; see
        // KEEP_SLOW_DB for the KEMAR margins) and the quiet-channel void (`classify`).
        if now.is_finite()
            && now > 1e-20 * self.len
            && now + e1 >= rise * old
            && now >= e2
            && now < jump * e1
        {
            let s = usize::from(c[1] > c[0]);
            if s != self.s {
                (self.acc, self.acc_lo, self.s) = ([0.0; 5], 0.0, s);
            }
            for (a, v) in self
                .acc
                .iter_mut()
                .zip([c[s], c[1 - s], c[2], c[3 + s], 1.0])
            {
                *a = KEEP_SLOW_LAMBDA * *a + v;
            }
            self.acc_lo = KEEP_SLOW_LAMBDA * self.acc_lo + lo[s];
        } else {
            self.acc.iter_mut().for_each(|a| *a *= self.dec);
            self.acc_lo *= self.dec;
        }
        if !(self.acc.iter().all(|a| a.is_finite()) && self.acc_lo.is_finite())
            || self.acc[4] < 1e-6
        {
            (self.acc, self.acc_lo) = ([0.0; 5], 0.0);
        }
        let [es, ew, x, eb, n] = self.acc;
        let db = |a: f64, b: f64| 10.0 * (a.max(1e-30) / b.max(1e-30)).log10();
        let ok = n >= KEEP_SLOW_MIN_N
            && es > 0.0
            && es >= KEEP_SLOW_LF_SHARE * eb
            && self.acc_lo >= KEEP_SLOW_SPREAD * es
            && es - self.acc_lo >= KEEP_SLOW_SPREAD * es
            && db(es, ew) >= KEEP_MUTE_RAW_DB;
        self.db = if ok {
            db(es, inphase_residual(es, ew, x))
        } else {
            0.0
        };
        self.mute = ok && self.db >= KEEP_SLOW_DB;
    }
}

/// Linear ramp 0 at `lo` .. 1 at `hi`, clamped.
#[inline]
fn ramp(x: f64, lo: f64, hi: f64) -> f64 {
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}

/// Per-band estimate (also exposed for tests/diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BandEstimate {
    pub g_l: f32,
    pub g_r: f32,
    /// Direct weight w.
    pub w: f32,
    /// Fractional grid position (0 = -width, G-1 = +width).
    pub u: f32,
    /// Upmix v2 keep (passthrough) power share of the band, `1 - w_pan` (0 in `Relocate`).
    /// Set by the classifier only; the onset rule never touches it (design §4.5).
    pub w_keep: f32,
    /// Classifier diagnostics (Auto, last block; 0 elsewhere): non-real share `q` of the
    /// coherent cross-spectrum, significance `z` of its non-real part (noise std units),
    /// coherence `g` used for the noise floor, raw band evidence `e`.
    pub k_q: f32,
    pub k_z: f32,
    pub k_g: f32,
    pub k_e: f32,
    /// Classifier onset share of the last block (0 = steady, 1 = fresh content dominates
    /// the band by >= 12 dB: the keep weight may then switch in one block).
    pub k_on: f32,
    /// Classifier diagnostics: power-weighted mean of Re C/n (real coherent part) and the
    /// non-real coherence ν of the last block.
    pub k_re: f32,
    pub k_nu: f32,
    /// Classifier onset diagnostics (D-080, last block): rise (dB) of the louder and of
    /// the quieter channel over their history, and the non-real part over its noise model.
    pub k_rs: f32,
    pub k_rw: f32,
    pub k_imx: f32,
}

/// Bark (Traunmüller-ish Zwicker approximation).
fn bark(f: f64) -> f64 {
    13.0 * (0.00076 * f).atan() + 3.5 * (f / 7500.0).powi(2).atan()
}

/// Causal, identity-summing band bank for the time-domain synthesis (D-140): a subtraction
/// tree `band_i = LP_i(r_i)`, `r_{i+1} = r_i - band_i`, last band = the residual, so the
/// bands sum to the input EXACTLY (to f64 rounding) for any filters, with zero delay. LP_i:
/// 2nd-order critically damped (Q = 0.5) low-pass at crossover i (RBJ bilinear): the
/// complementary `1 - LP` has a +1 dB peak (Butterworth +2 dB), the gentlest
/// phase of the 12 dB/oct choices. Where neighbouring bands carry the same coefficients
/// their sum is the input; where they differ the overlap mixes them smoothly.
struct BandBank {
    /// Per crossover: [b0, b1, b2, a1, a2].
    coef: Vec<[f64; 5]>,
    /// Per channel, per crossover: TDF-II state.
    z: [Vec<[f64; 2]>; 2],
    /// Residual scratch (f64, len B).
    res: Vec<f64>,
    /// Band signals, `[band][channel]` blocks of B samples.
    out: Vec<f32>,
    block: usize,
}

impl BandBank {
    fn new(sample_rate: f64, block: usize, xover_hz: &[f64]) -> Result<Self, ConvError> {
        if xover_hz
            .iter()
            .any(|&f| !(f > 0.0 && f < 0.49 * sample_rate))
            || xover_hz.windows(2).any(|w| w[1] <= w[0])
        {
            return Err(ConvError::Params("upmix: synthesis crossovers".into()));
        }
        let q = SYN_Q;
        let coef = xover_hz
            .iter()
            .map(|&f| {
                let w0 = 2.0 * std::f64::consts::PI * f / sample_rate;
                let (sn, cs) = w0.sin_cos();
                let al = sn / (2.0 * q);
                let a0 = 1.0 + al;
                let b1 = (1.0 - cs) / a0;
                [0.5 * b1, b1, 0.5 * b1, -2.0 * cs / a0, (1.0 - al) / a0]
            })
            .collect();
        let n = xover_hz.len();
        Ok(BandBank {
            coef,
            z: [vec![[0.0; 2]; n], vec![[0.0; 2]; n]],
            res: vec![0.0; block],
            out: vec![0.0; (n + 1) * 2 * block],
            block,
        })
    }
    fn reset(&mut self) {
        self.z.iter_mut().for_each(|z| z.fill([0.0; 2]));
        self.out.fill(0.0);
    }
    /// Split one block of both channels into the bands.
    fn process(&mut self, x: [&[f32]; 2]) {
        let b = self.block;
        let n = self.coef.len();
        for (ch, xc) in x.into_iter().enumerate() {
            for (r, v) in self.res.iter_mut().zip(xc) {
                *r = *v as f64;
            }
            for i in 0..=n {
                let o = &mut self.out[(i * 2 + ch) * b..(i * 2 + ch + 1) * b];
                if i == n {
                    for (d, r) in o.iter_mut().zip(&self.res) {
                        *d = *r as f32;
                    }
                    break;
                }
                let [b0, b1, b2, a1, a2] = self.coef[i];
                let [mut z0, mut z1] = self.z[ch][i];
                for (d, r) in o.iter_mut().zip(self.res.iter_mut()) {
                    let xin = *r;
                    let y = b0 * xin + z0;
                    z0 = b1 * xin - a1 * y + z1;
                    z1 = b2 * xin - a2 * y;
                    *d = y as f32;
                    *r = xin - y;
                }
                // Flush denormal-range state in long silence.
                if z0.abs() < 1e-30 {
                    z0 = 0.0;
                }
                if z1.abs() < 1e-30 {
                    z1 = 0.0;
                }
                self.z[ch][i] = [z0, z1];
            }
        }
    }
    fn band(&self, i: usize, ch: usize) -> &[f32] {
        let b = self.block;
        &self.out[(i * 2 + ch) * b..(i * 2 + ch + 1) * b]
    }
}

/// One synthesis band's coefficients on its (L, R) band signals (D-140).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SynCoef {
    /// Lower grid source of the direct part (the other is `j + 1`).
    j: usize,
    /// Direct part to grid sources `j`, `j + 1`: coefficients on (L, R).
    d: [[f32; 2]; 2],
    /// Ambience feeds (left, right): coefficients on (L, R).
    a: [[f32; 2]; 2],
    /// Kept path: L -> kept left, R -> kept right.
    k: f32,
}

/// `dst[t] += (o + r[t]·(n - o)) · (xl[t], xr[t])` for one coefficient pair ramped across
/// the block (the contribution, not the result, is interpolated: exact on both ends).
#[inline]
fn mix_ramped(dst: &mut [f32], xl: &[f32], xr: &[f32], r: &[f32], o: [f32; 2], n: [f32; 2]) {
    let (dl, dr) = (n[0] - o[0], n[1] - o[1]);
    for (((d, l), rr), r) in dst.iter_mut().zip(xl).zip(xr).zip(r) {
        *d += (o[0] + r * dl) * l + (o[1] + r * dr) * rr;
    }
}

/// Band edges over bins `0..bins` (strictly increasing, first 0, last bins).
fn band_edges(bins: usize, sample_rate: f64, num_bands: usize) -> Vec<usize> {
    let df = sample_rate / (2.0 * (bins - 1) as f64);
    let zmax = bark(sample_rate / 2.0);
    let mut edges = vec![0usize];
    for i in 1..num_bands {
        let zi = zmax * i as f64 / num_bands as f64;
        let k = (0..bins)
            .find(|&k| bark(k as f64 * df) >= zi)
            .unwrap_or(bins);
        let prev = *edges.last().unwrap_or(&0);
        if k > prev && k < bins {
            edges.push(k);
        }
    }
    edges.push(bins);
    edges
}

/// Pan image law (D-240): pan position `t` in [-1, 1] (`1 - 4φ/π`, + = left) -> image position
/// in [-1, 1] (azimuth / width). Odd, strictly increasing for `c` in (0, 1] (slope
/// `c + 3(1 - c)t²` >= c > 0), slope `c` at the centre, fixed points 0 and ±1, C-infinity (no
/// kink: a moving pan stays smooth). `c = 1` returns `t` exactly (`t * (1 + 0·t²)`).
/// Runs on the audio thread (two multiplies per band).
#[inline]
pub fn pan_image(t: f64, c: f64) -> f64 {
    t * (c + (1.0 - c) * t * t)
}

/// Inverse of [`pan_image`] on [-1, 1] (setup only: the level reference of each grid source).
/// Exact at 0, ±1 and for `c = 1`; elsewhere Newton from a bisection-safe start, to ~1e-15.
pub fn pan_image_inv(y: f64, c: f64) -> f64 {
    if c == 1.0 || y == 0.0 {
        return y;
    }
    if y.abs() >= 1.0 {
        return y.signum();
    }
    let a = y.abs();
    // h is convex on [0, 1] with h(0) = 0, h(1) = 1: Newton from t = 1 decreases monotonically
    // onto the root (no overshoot), so a fixed iteration count is safe.
    let mut t = 1.0f64;
    for _ in 0..60 {
        let f = pan_image(t, c) - a;
        let d = c + 3.0 * (1.0 - c) * t * t;
        let n = t - f / d;
        if (n - t).abs() <= 1e-16 {
            t = n;
            break;
        }
        t = n;
    }
    t.clamp(0.0, 1.0).copysign(y)
}

/// Solve one band from its (coupled, normalised: a + d = 1) covariance.
fn solve_band(a: f64, d: f64, c: f64, p: &UpmixParams, step: f64) -> BandEstimate {
    let diff = a - d;
    let r = (diff * diff + 4.0 * c * c).sqrt().min(1.0);
    if r.is_nan() || r <= 1e-9 {
        // Fully diffuse (or silent): no direct component.
        return BandEstimate {
            g_l: std::f32::consts::FRAC_1_SQRT_2,
            g_r: std::f32::consts::FRAC_1_SQRT_2,
            w: 0.0,
            u: (p.width_deg / step) as f32,
            ..Default::default()
        };
    }
    let lam1 = 0.5 * (1.0 + r);
    let f = (r / lam1).clamp(0.0, 1.0);
    let c2 = diff / r;
    let s2 = 2.0 * c / r;
    let cos_p = (0.5 * (1.0 + c2)).max(0.0).sqrt();
    let sin_p = (0.5 * (1.0 - c2)).max(0.0).sqrt();
    // Sign convention keeps the dominant channel's coefficient positive (no polarity
    // flips between bands/blocks). Anti-phase only flips the minor channel.
    let (gl, gr) = if s2 >= 0.0 {
        (cos_p, sin_p)
    } else if cos_p >= sin_p {
        (cos_p, -sin_p)
    } else {
        (-cos_p, sin_p)
    };
    let anti = 1.0 + s2.min(0.0);
    let w = f.powf(p.direct_exponent) * anti;
    let phi = sin_p.atan2(cos_p); // [0, π/2]
    let theta = p.width_deg * pan_image(1.0 - 4.0 * phi / std::f64::consts::PI, p.pan_center);
    let u = (theta + p.width_deg) / step;
    BandEstimate {
        g_l: gl as f32,
        g_r: gr as f32,
        w: w as f32,
        u: u as f32,
        ..Default::default()
    }
}

/// State of the `bank` synthesis (D-140), allocated only when selected.
struct SynState {
    /// Causal identity-summing band bank of the engine input.
    bank: BandBank,
    /// Per synthesis band: estimator band and interpolation weight (one band per
    /// estimator band: (b, 0)).
    rep: Vec<(usize, f32)>,
    /// Per synthesis band: coefficients of the previous block (ramp start) and of this one.
    coef_old: Vec<SynCoef>,
    coef_new: Vec<SynCoef>,
    /// Per-sample crossfade ramp of this block (0 -> 1 over the block, jump at onsets).
    ramp: Vec<f32>,
    /// Time-domain feed frames `[previous block, this block]` (2B): grid sources, the two
    /// ambience sources, the kept (L, R) path. Each is a true signal, FFT'd into its FDL.
    grid_fr: Vec<Vec<f32>>,
    /// Per grid source: (previous block non-zero, this block non-zero).
    grid_nz: Vec<(bool, bool)>,
    amb_fr: [Vec<f32>; 2],
    keep_fr: [Vec<f32>; 2],
    keep_nz: (bool, bool),
    /// Next block jumps to its coefficients (first block after construction/reset).
    fresh: bool,
}

impl SynState {
    fn reset(&mut self) {
        self.bank.reset();
        self.coef_old.fill(SynCoef::default());
        self.coef_new.fill(SynCoef::default());
        self.grid_fr.iter_mut().for_each(|f| f.fill(0.0));
        self.grid_nz.fill((false, false));
        self.amb_fr.iter_mut().for_each(|f| f.fill(0.0));
        self.keep_fr.iter_mut().for_each(|f| f.fill(0.0));
        self.keep_nz = (false, false);
        self.fresh = true;
    }
}

/// Per-bin coefficients of one block (`xfade` synthesis, D-200): the `build_feeds` law with
/// the HRTF share of the keep split folded in. Direct part to grid sources `j`, `j + 1`:
/// `g = [j·L, j·R, (j+1)·L, (j+1)·R]`; ambience matrix `m = [m_LL, m_LR (= m_RL), m_RR]`;
/// kept share `k`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct BinCoef {
    j: u32,
    g: [f32; 4],
    m: [f32; 3],
    k: f32,
}

/// State of the `xfade` synthesis (D-200), allocated only when selected. Each block's input
/// x_n enters as its zero-padded spectrum `A_n = FFT([x_n, 0])` (2B); the analysis frame is
/// `X_n = A_{n-1} + (-1)^k A_n` (= FFT([x_{n-1}, x_n])). The block is split by its crossfade
/// ramp w (raised cosine from the previous block's gains to this block's, a jump at onsets):
/// `V_n = FFT([w x_n, 0])`, `U_n = A_n - V_n`, both computed from `A_n` per bin (a cosine
/// window is a two-neighbour spectral convolution: no extra FFT). Every feed frame is then
/// `G_{n-2} U_{n-1} + G_{n-1} (V_{n-1} + (-1)^k U_n) + G_n (-1)^k V_n`, the spectrum of ONE
/// signal per feed whose gains crossfade over each block: frame n's halves agree with frame
/// n-1's and n+1's (no per-partition gain switch at the output block edge, D-140 mechanism 2).
struct XfState {
    /// Per channel: `A` of the previous block and of this block.
    a_prev: [Spectrum; 2],
    a_cur: [Spectrum; 2],
    /// Per channel: ramp split (`U`, `V`) of the previous block and of this block.
    u_prev: [Spectrum; 2],
    v_prev: [Spectrum; 2],
    u_cur: [Spectrum; 2],
    v_cur: [Spectrum; 2],
    /// Per-bin coefficients of the last three blocks (ring; `head` = this block).
    coef: [Vec<BinCoef>; 3],
    head: usize,
    /// 2B input frame (second half always zero).
    tmp: Vec<f32>,
    /// Keep weights of the previous block (a classifier switch may jump the ramp).
    wk_prev: Vec<f32>,
    /// `e^{jπ/B}`: the raised-cosine ramp `0.5 - 0.5 cos(π (i + 1) / B)` in the 2B spectrum.
    rot: (f32, f32),
    /// Next block jumps to its coefficients (first block after construction/reset).
    fresh: bool,
}

impl XfState {
    fn new(bins: usize, nb: usize) -> Self {
        let block = bins - 1;
        let z = || [Spectrum::zeros(bins), Spectrum::zeros(bins)];
        let th = std::f64::consts::PI / block as f64;
        XfState {
            a_prev: z(),
            a_cur: z(),
            u_prev: z(),
            v_prev: z(),
            u_cur: z(),
            v_cur: z(),
            coef: [
                vec![BinCoef::default(); bins],
                vec![BinCoef::default(); bins],
                vec![BinCoef::default(); bins],
            ],
            head: 0,
            tmp: vec![0.0; 2 * block],
            wk_prev: vec![0.0; nb],
            rot: (th.cos() as f32, th.sin() as f32),
            fresh: true,
        }
    }
    fn reset(&mut self) {
        for x in [
            &mut self.a_prev,
            &mut self.a_cur,
            &mut self.u_prev,
            &mut self.v_prev,
            &mut self.u_cur,
            &mut self.v_cur,
        ] {
            x.iter_mut().for_each(Spectrum::clear);
        }
        self.coef
            .iter_mut()
            .for_each(|c| c.fill(BinCoef::default()));
        self.wk_prev.fill(0.0);
        self.fresh = true;
    }
}

/// `U = (1 - s)(A - C)`, `V = A - U` for one channel, `C = FFT([c x, 0])` with the raised
/// cosine `c(i) = 0.5 - 0.5 cos(π (i + 1) / B)`: `C[k] = A[k]/2 - (e^{jπ/B} A[k-1] +
/// e^{-jπ/B} A[k+1]) / 4` (A real-signal spectrum: `A[-1] = conj A[1]`, `A[B+1] = conj
/// A[B-1]`). The ramp is `w = s + (1 - s) c`: 0 just before the block, 1 at its last sample.
fn ramp_split(a: &Spectrum, u: &mut Spectrum, v: &mut Spectrum, rot: (f32, f32), s: f32) {
    let n = a.bins();
    let (cr, ci) = rot;
    let os = 1.0 - s;
    let (ar, ai) = (&a.re[..n], &a.im[..n]);
    let (ur, ui) = (&mut u.re[..n], &mut u.im[..n]);
    let (vr, vi) = (&mut v.re[..n], &mut v.im[..n]);
    let mut put = |k: usize, (pr, pi): (f32, f32), (qr, qi): (f32, f32)| {
        // rot·A[k-1] + conj(rot)·A[k+1]
        let sr = cr * (pr + qr) - ci * (pi - qi);
        let si = cr * (pi + qi) + ci * (pr - qr);
        let (xr, xi) = (ar[k], ai[k]);
        let (cre, cim) = (0.5 * xr - 0.25 * sr, 0.5 * xi - 0.25 * si);
        let (u0, u1) = (os * (xr - cre), os * (xi - cim));
        ur[k] = u0;
        ui[k] = u1;
        vr[k] = xr - u0;
        vi[k] = xi - u1;
    };
    put(0, (ar[1], -ai[1]), (ar[1], ai[1]));
    for k in 1..n - 1 {
        put(k, (ar[k - 1], ai[k - 1]), (ar[k + 1], ai[k + 1]));
    }
    put(n - 1, (ar[n - 2], ai[n - 2]), (ar[n - 2], -ai[n - 2]));
}

pub struct Upmixer {
    params: UpmixParams,
    fft: BlockFft,
    frames: [Vec<f32>; 2],
    x: [Spectrum; 2],
    /// Band k covers bins `edges[k]..edges[k+1]`.
    edges: Vec<usize>,
    /// Per bin: lower band index and interpolation weight toward band+1.
    bin_band: Vec<usize>,
    bin_t: Vec<f32>,
    /// Smoothed covariance per band: [P_LL, P_RR, Re P_LR].
    cov: Vec<[f64; 3]>,
    alpha: f64,
    est: Vec<BandEstimate>,
    /// Grid direction azimuths actually used (deg, +left), index = grid position.
    grid_az: Vec<f64>,
    grid_filters: Vec<FilterPair>,
    grid_fdls: Vec<Fdl>,
    touch: Vec<(usize, usize)>,
    amb_filters: [FilterPair; 2],
    /// Per bin: ambience-pair powers and cross-power `[A_LL, A_RR, R_LR]`.
    amb_pow: Vec<[f32; 3]>,
    /// Per grid source, per bin: cross-power with the left / right ambience source.
    grid_amb: Vec<Vec<[f32; 2]>>,
    /// Per neighbouring grid pair (j, j+1): pink-weighted normalised coherence.
    pair_rho: Vec<f32>,
    sources: Vec<(usize, f64)>,
    amb_fdls: [Fdl; 2],
    acc: [Spectrum; 2],
    step: f64,
    /// Onset-rule blend of the last block (0 = normal coupling, 1 = fully broadband).
    onset: f32,
    // ---- upmix v2 classifier + keep (passthrough) path (D-035) ----
    /// Classifier smoothing coefficient (`keep_smoothing_ms`).
    keep_alpha: f64,
    /// Per bin: smoothed [Re L·R*, Im L·R*, |L|², |R|²].
    kim: Vec<[f64; 4]>,
    /// Per bin: classifier norm sqrt(P_L P_R) of this block, 0 = bin excluded (scratch).
    kmag: Vec<f64>,
    /// Per bin: smoothed power (L, R) before this frame (scratch, D-080).
    khist: Vec<[f64; 2]>,
    /// Per band + broadband: smoothed [P_LL, P_RR, Re P_LR] at the classifier rate.
    kcov: Vec<[f64; 3]>,
    /// Per band: keep weight of the last block (copied into `est[b].w_keep`).
    wkeep: Vec<f32>,
    /// Per band + broadband: keep evidence of the current block (scratch).
    kev: Vec<f64>,
    /// Per band: smoothed Σ w_i² p_i² (effective-frame count, `classify`).
    kq2: Vec<f64>,
    /// Per band + broadband: effective number of averaged frames of this block.
    kneff: Vec<f64>,
    /// Per bin: this block's [|L|², |R|², Re L·R*, Im L·R*] (scratch).
    kraw: Vec<[f64; 4]>,
    /// Per band: classification bin range (band widened to >= KEEP_MIN_HZ), then the
    /// broadband range (all bins).
    krange: Vec<(usize, usize)>,
    /// Kept part of the last block, `sqrt(w_keep)·gain·e^{-jωd}·x`, as 2B-frame spectra
    /// (the last B samples of their inverse are the kept output). Valid if `keep_active`.
    keep: [Spectrum; 2],
    keep_active: bool,
    /// Per bin: `keep_gain / (2B) · e^{-jω_k d}` (re, im), d = keep-path delay (aligns the kept
    /// HF part with the LF split's delayed direct branch, so LP + HP stays an allpass).
    keep_rot: Vec<(f32, f32)>,
    keep_gain: f64,
    /// Test hook: force every band's keep weight (Auto mode), see `force_keep`.
    forced_keep: Option<f32>,
    /// Per band: Schmitt target of the keep weight (0 or 1).
    ktgt: Vec<f64>,
    /// Per band + broadband: significance (0..1) of the range's own coherent content
    /// (scratch).
    kown: Vec<f64>,
    /// Per band + broadband: classifier onset share of this block (scratch).
    kfresh: Vec<f64>,
    /// Per band + broadband: raw power (L, R) of the previous block.
    klast: Vec<[f64; 2]>,
    /// Per band + broadband: onset share measured in the previous block.
    kfr_last: Vec<f64>,
    /// Per band + broadband: raw power (L, R) of the previous block over the classifier
    /// bins (`kmag` > 0), for the one-channel test (D-181).
    klastn: Vec<[f64; 2]>,
    /// Raw-mute window (D-180, `mute_window`): low-pass biquad states [channel][stage]
    /// (DF2T), coefficients [b0, b1, b2, a1, a2] per stage, per-channel low-band level per
    /// sub-window, window length (sub-windows), window state (sub-windows collected, 0 =
    /// idle; louder channel; low-band energy of both channels; broadband energy of the louder),
    /// and the outcome for the classifier: pending (a window is open) / mute run active, its
    /// louder channel.
    tm_z: [[[f64; 2]; KEEP_MUTE_LP_Q.len()]; 2],
    tm_c: [[f64; 5]; KEEP_MUTE_LP_Q.len()],
    tm_lev: [f64; 2],
    tm_ring: [[f64; 5]; KEEP_MUTE_DET],
    tm_x: f64,
    tm_ref: [f64; 2],
    tm_a: f64,
    tm_win: u32,
    tm_n: u32,
    tm_s: usize,
    tm_e: [f64; 2],
    tm_eb: f64,
    tm_pend: bool,
    tm_mute: bool,
    /// Window gate (dB) for this block size (`KEEP_MUTE_WIN_DB` / `_B256`).
    tm_gate: f64,
    tm_ms: usize,
    /// First bin at or above `KEEP_MUTE_HZ` (end of the frame-mute range, D-180).
    kbin_mute: usize,
    /// Frame-mute run (D-180): consecutive qualifying blocks (0 = none), its louder channel,
    /// and the run length that confirms it.
    kmute_n: u32,
    kmute_s: usize,
    /// Per band: no fresh two-channel onset since the current raw-mute candidate started (the
    /// verdict may cover it, D-187).
    kmute_band: Vec<bool>,
    /// The previous block had a broadband fresh onset; blocks since the current broadband
    /// onset began (its own onset blocks are 0 and 1).
    ktm_prev: bool,
    kcand_age: u32,
    /// A raw mute was confirmed or pending in the previous block.
    kmute_act: bool,
    kmute_need: u32,
    /// Dominance (dB) of a window closed in the last block, else 0 (diagnostics).
    tm_db: f64,
    /// Raw (pre-removal) low-band dominance of that window (diagnostics).
    tm_raw: f64,
    /// Slow raw mute (D-195): onset-weighted low-band statistics of rising chunks.
    slow: SlowMute,
    /// Per band: follows the slow-mute verdict this block (scratch).
    kslow: Vec<bool>,
    /// Broadband one-channel run (D-080): consecutive blocks passing the test since an onset
    /// (0 = none), and whether it relied on a decaying tail (D-181).
    kone_n: u32,
    kone_tail: bool,
    /// Per band + broadband: this block is an onset whose fresh frame is real-positive
    /// (provably panned) (scratch).
    kfpan: Vec<bool>,
    /// Per band + broadband: this block is an unconfirmed one-channel onset: the keep
    /// target holds (D-080) (scratch).
    kfhold: Vec<bool>,
    /// Per band + broadband: consecutive blocks whose raw frame is real-positive (D-081).
    kreal: Vec<u32>,
    /// Per band: keep target decided in a held block (D-080), applied next block unless
    /// the onset is confirmed; < 0 = none.
    kpend: Vec<f64>,
    /// Per band: onset share at the start of the current hold (released holds switch at it).
    kpend_fr: Vec<f64>,
    /// Max per-block change of the keep weight (slew limit, `KEEP_SLEW_MS`).
    kslew: f64,
    /// First bin used by the classifier statistics (>= KEEP_LO_HZ).
    kbin_lo: usize,
    /// `bank` synthesis state (D-140); `None` = per-bin synthesis.
    syn: Option<SynState>,
    /// `xfade` synthesis state (D-200); `None` = another synthesis.
    xf: Option<XfState>,
    /// Per band + broadband: classifier diagnostics of the last block, see
    /// [`Upmixer::classifier_diag`].
    kdiag: Vec<[f32; 12]>,
    fault: bool,
}

impl Upmixer {
    /// `set` must already be at `sample_rate`; `calibrate` returns the level scalar of a
    /// virtual source (D-018).
    pub fn new(
        set: &HrirSet,
        model: &mut dyn SourceModel,
        sample_rate: f64,
        block: usize,
        params: UpmixParams,
        keep_delay: usize,
    ) -> Result<Self, ConvError> {
        let p = params;
        let bad = |s: &str| ConvError::Params(format!("upmix: {s}"));
        if p.num_bands == 0 {
            return Err(bad("num_bands must be >= 1"));
        }
        if !(p.width_deg > 0.0 && p.width_deg <= 90.0) {
            return Err(bad("width_deg must be in (0, 90]"));
        }
        if !(p.pan_center > 0.0 && p.pan_center <= 1.0) {
            return Err(bad("pan_center must be in (0, 1]"));
        }
        if !(p.grid_step_deg > 0.0 && p.grid_step_deg <= p.width_deg) {
            return Err(bad("grid_step_deg must be in (0, width_deg]"));
        }
        if !(0.0..=1.0).contains(&p.band_coupling)
            || p.direct_exponent.is_nan()
            || p.direct_exponent <= 0.0
            || p.smoothing_ms.is_nan()
            || p.smoothing_ms < 0.0
            || p.ambient_gain.is_nan()
            || p.ambient_gain < 0.0
        {
            return Err(bad(
                "coupling in [0,1], exponent > 0, smoothing >= 0, gain >= 0",
            ));
        }
        if !(p.onset_db >= 0.0 && p.onset_db.is_finite())
            || (p.onset_db > 0.0 && !(p.onset_ramp_db > 0.0 && p.onset_ramp_db.is_finite()))
        {
            return Err(bad("onset_db >= 0 (0 = off), onset_ramp_db > 0"));
        }
        let ord = |lo: f64, hi: f64| lo.is_finite() && hi.is_finite() && lo >= 0.0 && hi > lo;
        if !(p.keep_smoothing_ms.is_finite() && p.keep_smoothing_ms >= 0.0)
            || !ord(p.keep_im_lo, p.keep_im_hi)
            || !ord(p.keep_purity_lo, p.keep_purity_hi)
            || !(0.0..0.5).contains(&p.keep_hysteresis)
            || !(0.0..=1.0).contains(&p.keep_coupling)
        {
            return Err(bad(
                "keep_smoothing_ms >= 0, 0 <= keep_*_lo < keep_*_hi, keep_hysteresis in [0, 0.5), keep_coupling in [0, 1]",
            ));
        }
        if keep_delay >= block {
            return Err(bad("keep-path delay must be < block"));
        }
        let fft = BlockFft::new(block)?;
        let bins = block + 1;
        let edges = band_edges(bins, sample_rate, p.num_bands);
        let nb = edges.len() - 1;
        let centres: Vec<f64> = (0..nb)
            .map(|b| 0.5 * (edges[b] as f64 + (edges[b + 1] - 1) as f64))
            .collect();
        let mut bin_band = vec![0usize; bins];
        let mut bin_t = vec![0.0f32; bins];
        for k in 0..bins {
            let kf = k as f64;
            if kf <= centres[0] {
                bin_band[k] = 0;
            } else if kf >= centres[nb - 1] {
                bin_band[k] = nb - 1;
            } else {
                let b = (0..nb - 1)
                    .find(|&b| kf >= centres[b] && kf < centres[b + 1])
                    .unwrap_or(nb - 1);
                bin_band[k] = b;
                if b + 1 < nb {
                    bin_t[k] = ((kf - centres[b]) / (centres[b + 1] - centres[b])) as f32;
                }
            }
        }
        let step = p.grid_step_deg;
        let g = (2.0 * p.width_deg / step).round() as usize + 1;
        let step = 2.0 * p.width_deg / (g - 1) as f64;
        let mut grid_az = Vec::with_capacity(g);
        let mut grid_filters = Vec::with_capacity(g);
        let mut grid_src = Vec::with_capacity(g);
        for j in 0..g {
            let az = -p.width_deg + j as f64 * step;
            let m = set.nearest(az, 0.0);
            grid_az.push(crate::layout::wrap_deg(set.positions()[m].azimuth_deg));
            // Coherent reference: a source panned to this grid azimuth has, on plain
            // playback, ear amplitudes (cos φ, sin φ) with φ from the inverted pan law (the
            // pan position whose image is this azimuth, D-240).
            let phi =
                std::f64::consts::FRAC_PI_4 * (1.0 - pan_image_inv(az / p.width_deg, p.pan_center));
            let gain = model.gain(m, [phi.cos(), phi.sin()])?;
            grid_filters.push(FilterPair::new(block, [set.ir(m, 0), set.ir(m, 1)], gain)?);
            grid_src.push((m, gain));
        }
        let parts = grid_filters[0].partitions();
        let grid_fdls = (0..g).map(|_| Fdl::new(parts, bins)).collect();
        let ml = set.nearest(p.ambient_azimuth_deg, 0.0);
        let mr = set.nearest(-p.ambient_azimuth_deg, 0.0);
        // Uncorrelated reference: a_L alone plays in the left ear only.
        let gl = p.ambient_gain * model.gain(ml, [1.0, 0.0])?;
        let gr = p.ambient_gain * model.gain(mr, [0.0, 1.0])?;
        // Cross-power tables for the coherence-aware split (module docs).
        let (sl, sr) = ((ml, gl), (mr, gr));
        // Pink-weighted (broadband) cross-powers: alpha must not vary across bins for a
        // given band estimate, or it aliases like any non-flat per-bin gain (per-bin
        // tables measured click leakage -22.8 dB vs -27..-38 dB at B=64..256).
        let a_ll = model.pink_cross(sl, sl)? as f32;
        let a_rr = model.pink_cross(sr, sr)? as f32;
        let a_lr = model.pink_cross(sl, sr)? as f32;
        let amb_pow: Vec<[f32; 3]> = vec![[a_ll, a_rr, a_lr]; bins];
        let mut grid_amb = Vec::with_capacity(g);
        for &src in &grid_src {
            let cl = model.pink_cross(src, sl)? as f32;
            let cr = model.pink_cross(src, sr)? as f32;
            grid_amb.push(vec![[cl, cr]; bins]);
        }
        // Pink-weighted normalised coherence of neighbouring grid sources (pan
        // normalisation; one number per pair so the pan gains stay FLAT across bins).
        let mut pair_rho = Vec::with_capacity(g.saturating_sub(1));
        for jj in 0..g.saturating_sub(1) {
            let (a, b) = (grid_src[jj], grid_src[jj + 1]);
            let n = (model.pink_cross(a, a)? * model.pink_cross(b, b)?).sqrt();
            let r = model.pink_cross(a, b)?;
            pair_rho.push(if n > 0.0 {
                (r / n).clamp(0.0, 1.0) as f32
            } else {
                1.0
            });
        }
        let mut sources = grid_src.clone();
        sources.push((ml, gl));
        sources.push((mr, gr));
        let amb_filters = [
            FilterPair::new(block, [set.ir(ml, 0), set.ir(ml, 1)], gl)?,
            FilterPair::new(block, [set.ir(mr, 0), set.ir(mr, 1)], gr)?,
        ];
        let alpha = if p.smoothing_ms > 0.0 {
            (-(block as f64) / (p.smoothing_ms * 1e-3 * sample_rate)).exp()
        } else {
            0.0
        };
        let min_bins =
            ((KEEP_MIN_HZ * 2.0 * block as f64 / sample_rate).ceil() as usize).clamp(1, bins);
        // Classification ranges, plus a last broadband range (all bins).
        let krange = (0..nb)
            .map(|b| {
                let (mut lo, mut hi) = (edges[b], edges[b + 1]);
                while hi - lo < min_bins {
                    lo = lo.saturating_sub(1);
                    if hi - lo < min_bins && hi < bins {
                        hi += 1;
                    }
                }
                (lo, hi)
            })
            .chain(std::iter::once((0, bins)))
            .collect();
        let keep_alpha = if p.keep_smoothing_ms > 0.0 {
            (-(block as f64) / (p.keep_smoothing_ms * 1e-3 * sample_rate)).exp()
        } else {
            0.0
        };
        // Kept path level (D-016): plain playback through the LF split's HP branch and the
        // keep delay, summed with the delayed LP branch. 1 (to rounding) when the delays
        // match (LR4 LP + HP is an allpass); computed, not assumed.
        let keep_gain = if p.mode == UpmixMode::Relocate {
            1.0
        } else {
            model.keep_gain(keep_delay)?
        };
        // Overlap-save scale: an unnormalised inverse of `x / (2B)` returns the frame.
        let kscale = keep_gain / (2 * block) as f64;
        let keep_rot = (0..bins)
            .map(|k| {
                let ph = -std::f64::consts::PI * (k * keep_delay) as f64 / block as f64;
                ((kscale * ph.cos()) as f32, (kscale * ph.sin()) as f32)
            })
            .collect();
        let syn = if p.synth == UpmixSynth::Bank && p.mode != UpmixMode::Passthrough {
            // One synthesis band per estimator band, crossing over half a bin below the
            // first bin of the upper band (more, narrower bands overlap more: +0.75 dB at 2
            // per band on the DAR sweep, D-140).
            let xover: Vec<f64> = edges[1..nb]
                .iter()
                .map(|&e| (e as f64 - 0.5) * sample_rate / (2.0 * block as f64))
                .collect();
            Some(SynState {
                bank: BandBank::new(sample_rate, block, &xover)?,
                rep: (0..nb).map(|b| (b, 0.0)).collect(),
                coef_old: vec![SynCoef::default(); nb],
                coef_new: vec![SynCoef::default(); nb],
                ramp: vec![0.0; block],
                grid_fr: vec![vec![0.0; 2 * block]; g],
                grid_nz: vec![(false, false); g],
                amb_fr: [vec![0.0; 2 * block], vec![0.0; 2 * block]],
                keep_fr: [vec![0.0; 2 * block], vec![0.0; 2 * block]],
                keep_nz: (false, false),
                fresh: true,
            })
        } else {
            None
        };
        let xf = (p.synth == UpmixSynth::Xfade && p.mode != UpmixMode::Passthrough)
            .then(|| XfState::new(bins, nb));
        Ok(Upmixer {
            syn,
            xf,
            params: p,
            frames: [vec![0.0; 2 * block], vec![0.0; 2 * block]],
            x: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
            edges,
            bin_band,
            bin_t,
            cov: vec![[0.0; 3]; nb],
            alpha,
            est: vec![BandEstimate::default(); nb],
            grid_az,
            grid_filters,
            grid_fdls,
            touch: vec![(0, 0); g],
            amb_fdls: [Fdl::new(parts, bins), Fdl::new(parts, bins)],
            amb_filters,
            amb_pow,
            grid_amb,
            pair_rho,
            sources,
            acc: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
            step,
            onset: 0.0,
            keep_alpha,
            kim: vec![[0.0; 4]; bins],
            kmag: vec![0.0; bins],
            khist: vec![[0.0; 2]; bins],
            kcov: vec![[0.0; 3]; nb + 1],
            wkeep: vec![0.0; nb],
            kev: vec![0.0; nb + 1],
            kq2: vec![0.0; nb + 1],
            kneff: vec![0.0; nb + 1],
            kraw: vec![[0.0; 4]; bins],
            krange,
            keep: [Spectrum::zeros(bins), Spectrum::zeros(bins)],
            keep_active: false,
            keep_rot,
            keep_gain,
            forced_keep: None,
            ktgt: vec![0.0; nb],
            kbin_lo: ((KEEP_LO_HZ * 2.0 * block as f64 / sample_rate).ceil() as usize).max(1),
            kown: vec![0.0; nb + 1],
            kfresh: vec![0.0; nb + 1],
            klast: vec![[0.0; 2]; nb + 1],
            kfr_last: vec![0.0; nb + 1],
            klastn: vec![[0.0; 2]; nb + 1],
            tm_z: [[[0.0; 2]; KEEP_MUTE_LP_Q.len()]; 2],
            tm_c: KEEP_MUTE_LP_Q.map(|q| {
                let w0 = 2.0 * std::f64::consts::PI * KEEP_MUTE_LP_HZ / sample_rate;
                let (c, al) = (w0.cos(), w0.sin() / (2.0 * q));
                let a0 = 1.0 + al;
                let b0 = 0.5 * (1.0 - c) / a0;
                [b0, 2.0 * b0, b0, -2.0 * c / a0, (1.0 - al) / a0]
            }),
            tm_lev: [0.0; 2],
            tm_ring: [[0.0; 5]; KEEP_MUTE_DET],
            tm_x: 0.0,
            tm_ref: [0.0; 2],
            tm_a: (-(KEEP_MUTE_SUB.min(block) as f64) / (KEEP_MUTE_LEVEL_MS * 1e-3 * sample_rate))
                .exp(),
            tm_win: ((KEEP_MUTE_WIN_MS * 1e-3 * sample_rate / KEEP_MUTE_SUB.min(block) as f64)
                .round() as u32)
                .max(1),
            tm_n: 0,
            tm_s: 0,
            tm_e: [0.0; 2],
            tm_eb: 0.0,
            tm_pend: false,
            tm_mute: false,
            tm_gate: if block >= 256 {
                KEEP_MUTE_WIN_DB_B256
            } else {
                KEEP_MUTE_WIN_DB
            },
            tm_ms: 0,
            kbin_mute: (KEEP_MUTE_HZ * 2.0 * block as f64 / sample_rate).ceil() as usize,
            kmute_n: 0,
            kmute_s: 0,
            kmute_band: vec![false; nb],
            ktm_prev: false,
            kcand_age: 0,
            kmute_act: false,
            kmute_need: ((KEEP_MUTE_SPAN_MS * 1e-3 * sample_rate / block as f64).ceil() as u32)
                .max(2),
            tm_db: 0.0,
            tm_raw: 0.0,
            slow: SlowMute::new(sample_rate),
            kslow: vec![false; nb],
            kone_n: 0,
            kone_tail: false,
            kfpan: vec![false; nb + 1],
            kfhold: vec![false; nb + 1],
            kreal: vec![0; nb + 1],
            kpend: vec![-1.0; nb],
            kpend_fr: vec![0.0; nb],
            kslew: (block as f64 / (KEEP_SLEW_MS * 1e-3 * sample_rate)).min(1.0),
            kdiag: vec![[0.0; 12]; nb + 1],
            fft,
            fault: false,
        })
    }

    pub fn params(&self) -> &UpmixParams {
        &self.params
    }
    pub fn bands(&self) -> usize {
        self.edges.len() - 1
    }
    pub fn band_edges(&self) -> &[usize] {
        &self.edges
    }
    pub fn grid_azimuths(&self) -> &[f64] {
        &self.grid_az
    }
    /// (measurement, calibration gain) of every grid source, then the two ambience
    /// sources (left, right).
    pub fn sources(&self) -> &[(usize, f64)] {
        &self.sources
    }
    /// Estimates of the last processed block.
    pub fn estimates(&self) -> &[BandEstimate] {
        &self.est
    }
    /// Azimuth (deg, +left) of band `b` in the last block.
    pub fn band_azimuth(&self, b: usize) -> f64 {
        self.est
            .get(b)
            .map_or(0.0, |e| e.u as f64 * self.step - self.params.width_deg)
    }
    pub fn fault(&self) -> bool {
        self.fault
    }
    /// Onset-rule blend applied to the last block: 0 = normal band coupling, 1 = fully
    /// broadband (flat) estimates.
    pub fn onset_blend(&self) -> f32 {
        self.onset
    }
    /// Classifier diagnostics of the last block (Auto; tests/probes), per band then the
    /// broadband range: [0] raw-mute window dominance (dB, broadband, a window closed in this
    /// block, else 0; -99 = no low band), [1] its raw (pre-removal) dominance, [2] broadband one-channel flags (1 D-080
    /// confirmed, 2 frame-mute run confirmed, 4 window mute active, 8 frame-mute pending, 16
    /// D-080 pending, 32 slow raw mute D-195), [3] frame-mute dominance (dB, D-180 (a)), [4] frame level of the quieter channel re the louder (dB),
    /// [5] classifier onset share, [6] keep evidence e, [7] non-real share q, [8] / [9] rise of
    /// the louder / quieter channel (dB), [10] one-channel Im statistic over its model, [11]
    /// window state (1 mute active, 2 window open).
    pub fn classifier_diag(&self) -> &[[f32; 12]] {
        &self.kdiag
    }

    /// Slow raw mute (D-195) after the last block (tests/probes): verdict active, its louder
    /// channel (0 = L) and the onset-weighted low-band dominance (dB; 0 while the
    /// preconditions fail).
    pub fn slow_mute(&self) -> (bool, usize, f64) {
        (self.slow.mute, self.slow.s, self.slow.db)
    }

    pub fn block(&self) -> usize {
        self.fft.block()
    }
    /// Clear all signal state (input history, covariances, estimates, FDLs) AND the
    /// fault latch. No allocation.
    pub fn reset(&mut self) {
        self.frames.iter_mut().for_each(|f| f.fill(0.0));
        self.x.iter_mut().for_each(Spectrum::clear);
        self.cov.iter_mut().for_each(|c| *c = [0.0; 3]);
        self.est
            .iter_mut()
            .for_each(|e| *e = BandEstimate::default());
        self.grid_fdls.iter_mut().for_each(Fdl::reset);
        self.amb_fdls.iter_mut().for_each(Fdl::reset);
        self.touch.iter_mut().for_each(|t| *t = (0, 0));
        self.onset = 0.0;
        self.kim.fill([0.0; 4]);
        self.kcov.iter_mut().for_each(|c| *c = [0.0; 3]);
        self.kq2.fill(0.0);
        self.kneff.fill(0.0);
        self.wkeep.fill(0.0);
        self.ktgt.fill(0.0);
        self.klast.fill([0.0; 2]);
        self.kfr_last.fill(0.0);
        self.klastn.fill([0.0; 2]);
        self.tm_z = [[[0.0; 2]; KEEP_MUTE_LP_Q.len()]; 2];
        self.tm_lev = [0.0; 2];
        self.tm_ring = [[0.0; 5]; KEEP_MUTE_DET];
        self.tm_x = 0.0;
        self.tm_ref = [0.0; 2];
        (self.tm_n, self.tm_s, self.tm_e, self.tm_eb) = (0, 0, [0.0; 2], 0.0);
        (self.tm_pend, self.tm_mute, self.tm_ms) = (false, false, 0);
        (self.kmute_n, self.kmute_s) = (0, 0);
        self.kmute_band.fill(false);
        (self.ktm_prev, self.kcand_age, self.kmute_act) = (false, 0, false);
        self.slow.reset();
        self.kslow.fill(false);
        self.kdiag.fill([0.0; 12]);
        (self.kone_n, self.kone_tail) = (0, false);
        self.kreal.fill(0);
        self.kpend.fill(-1.0);
        self.kpend_fr.fill(0.0);
        self.keep.iter_mut().for_each(Spectrum::clear);
        self.keep_active = false;
        if let Some(sy) = &mut self.syn {
            sy.reset();
        }
        if let Some(xf) = &mut self.xf {
            xf.reset();
        }
        self.fault = false;
    }

    /// One block of stereo in -> binaural out (all slices len B; outputs overwritten).
    pub fn process(&mut self, in_l: &[f32], in_r: &[f32], out_l: &mut [f32], out_r: &mut [f32]) {
        let b = self.fft.block();
        if out_l.len() != b || out_r.len() != b || !self.process_spectra(in_l, in_r) {
            self.fail(out_l, out_r);
            return;
        }
        // Standalone use has no DF EQ stage, so the kept part joins the HRTF part here
        // (inverse FFT is linear; both are 2B-frame spectra of the same overlap-save layout).
        if self.keep_active {
            for (a, k) in self.acc.iter_mut().zip(&self.keep) {
                for (x, y) in a.re.iter_mut().zip(&k.re) {
                    *x += *y;
                }
                for (x, y) in a.im.iter_mut().zip(&k.im) {
                    *x += *y;
                }
            }
        }
        let mut ok = self.fft.inverse(&self.acc[0], out_l);
        ok &= self.fft.inverse(&self.acc[1], out_r);
        if !ok {
            self.fail(out_l, out_r);
        }
    }

    /// One block up to (not including) the inverse FFT; result in [`Upmixer::acc`].
    /// Returns false (fault latched, `acc` zeroed) on a malformed call or FFT error.
    pub fn process_spectra(&mut self, in_l: &[f32], in_r: &[f32]) -> bool {
        let b = self.fft.block();
        if in_l.len() != b || in_r.len() != b {
            self.fault = true;
            self.acc[0].clear();
            self.acc[1].clear();
            return false;
        }
        if self.xf.is_some() {
            return self.process_xf(in_l, in_r);
        }
        let mut ok = true;
        for ((frame, x), inp) in self.frames.iter_mut().zip(&mut self.x).zip([in_l, in_r]) {
            frame.copy_within(b.., 0);
            frame[b..].copy_from_slice(inp);
            ok &= self.fft.forward(frame, x);
        }
        self.acc[0].clear();
        self.acc[1].clear();
        match self.params.mode {
            UpmixMode::Relocate => {
                self.analyse();
                if self.syn.is_some() {
                    ok &= self.synthesise(in_l, in_r, false);
                } else {
                    self.build_feeds();
                }
                self.mac_all();
            }
            UpmixMode::Auto => {
                self.analyse();
                self.mute_window(in_l, in_r);
                self.classify();
                if self.syn.is_some() {
                    ok &= self.synthesise(in_l, in_r, true);
                } else {
                    self.split_keep(false);
                    self.build_feeds();
                }
                self.mac_all();
            }
            UpmixMode::Passthrough => self.split_keep(true),
        }
        if !ok {
            self.fault = true;
            self.acc[0].clear();
            self.acc[1].clear();
            self.keep_active = false;
        }
        ok
    }

    fn mac_all(&mut self) {
        for (fdl, filt) in self.grid_fdls.iter().zip(&self.grid_filters) {
            mac_fdl(&mut self.acc, fdl, filt);
        }
        for (fdl, filt) in self.amb_fdls.iter().zip(&self.amb_filters) {
            mac_fdl(&mut self.acc, fdl, filt);
        }
    }

    /// Kept (passthrough) part of the last block as 2B-frame spectra, if any: L -> left
    /// ear, R -> right ear, already level-calibrated and delayed. It must join the output
    /// AFTER the DF EQ (it carries the source's own cues, not KEMAR's measurement chain).
    pub fn keep_spectra(&self) -> Option<&[Spectrum; 2]> {
        self.keep_active.then_some(&self.keep)
    }

    /// Kept-path level scalar (D-016, from [`SourceModel::keep_gain`]).
    pub fn keep_gain(&self) -> f64 {
        self.keep_gain
    }

    /// Upmix v2 classifier (Auto): per band, the share of coherent content whose
    /// cross-spectrum is not real-positive, i.e. carries an inter-channel time/phase
    /// offset. Uses the RAW (uncoupled, onset-independent) per-band statistics: the onset
    /// rule only changes the direction estimate, never these weights (design §4.5).
    fn classify(&mut self) {
        let [xl, xr] = &self.x;
        let a = self.keep_alpha;
        let p = &self.params;
        let h = p.keep_hysteresis;
        let nb = self.wkeep.len();
        let last = xl.bins().saturating_sub(1);
        for k in 0..xl.bins() {
            let (lr, li, rr, ri) = (
                xl.re[k] as f64,
                xl.im[k] as f64,
                xr.re[k] as f64,
                xr.im[k] as f64,
            );
            let (pl, pr) = (lr * lr + li * li, rr * rr + ri * ri);
            let re = lr * rr + li * ri;
            let im = li * rr - lr * ri;
            self.kraw[k] = [pl, pr, re, im];
            let c = &mut self.kim[k];
            self.khist[k] = [c[2], c[3]];
            for (v, x) in c.iter_mut().zip([re, im, pl, pr]) {
                *v = a * *v + (1.0 - a) * x;
                if !v.is_finite() || v.abs() < 1e-30 {
                    *v = 0.0;
                }
            }
            // Per-bin norm n = sqrt(P_L P_R) (smoothed). DC, Nyquist (real-only) and bins
            // below KEEP_LO_HZ are excluded from the statistics (n = 0).
            let n = (c[2] * c[3]).sqrt();
            self.kmag[k] = if n > 1e-30 && k >= self.kbin_lo && k < last {
                n
            } else {
                0.0
            };
        }
        let mut pmax = 0.0f64;
        // The broadband range (index nb) first: its one-channel onset gates the bands'.
        let (mut bb_one, mut bb_one_now) = (false, false);
        let mut bb_mute = (false, false);
        let mut ms = 0usize;
        let mut bb_start = false;
        for bi in std::iter::once(nb).chain(0..nb) {
            let (lo, hi) = self.krange[bi];
            let mut raw = [0.0f64; 3];
            let mut fim = 0.0f64;
            // Power-weighted (weight n_k) means of |C_k/n_k|², (Im C_k/n_k)², Re C_k/n_k.
            let (mut c2, mut im2, mut sre, mut su, mut su2) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
            let mut os = OneStats::default();
            // Bins more than 30 dB below the range's mean carry nothing audible.
            let kp = self.kcov[bi];
            let nfl = 1e-3 * (kp[0] * kp[1]).sqrt() / (hi - lo).max(1) as f64;
            for (((r, c), n), hs) in self.kraw[lo..hi]
                .iter()
                .zip(&self.kim[lo..hi])
                .zip(&self.kmag[lo..hi])
                .zip(&self.khist[lo..hi])
            {
                raw[0] += r[0];
                raw[1] += r[1];
                raw[2] += r[2];
                if *n > nfl && *n > 0.0 {
                    let im = c[1] * c[1] / n;
                    im2 += im;
                    c2 += im + c[0] * c[0] / n;
                    sre += c[0];
                    su += n;
                    su2 += n * n;
                }
                if *n > 0.0 {
                    // Frame statistics over the classifier bins only (>= KEEP_LO_HZ, no
                    // DC / Nyquist): anti-phase or shifted bass below the LF split must not
                    // fail the real-frame or one-channel tests (D-182).
                    os.raw[0] += r[0];
                    os.raw[1] += r[1];
                    os.raw[2] += r[2];
                    fim += r[3].abs();
                    let (el, er) = (r[0] * hs[1], r[1] * hs[0]);
                    os.hist[0] += hs[0];
                    os.hist[1] += hs[1];
                    os.im2 += r[3] * r[3];
                    os.e[0] += el;
                    os.e[1] += er;
                    os.e2[0] += el * el;
                    os.e2[1] += er * er;
                }
            }
            os.lf = [os.raw[0], os.raw[1]];
            os.lfc = 0.0;
            if bi == nb {
                os.lf = [0.0; 2];
                for k in lo..hi.min(self.kbin_mute) {
                    if self.kmag[k] > 0.0 {
                        os.lf[0] += self.kraw[k][0];
                        os.lf[1] += self.kraw[k][1];
                        os.lfc += self.kraw[k][2];
                    }
                }
            } else {
                os.lfc = os.raw[2];
            }
            os.last = self.klastn[bi];
            self.klastn[bi] = if (os.raw[0] + os.raw[1]).is_finite() {
                [os.raw[0], os.raw[1]]
            } else {
                [0.0; 2]
            };
            self.kdiag[bi][4] = (10.0
                * (os.raw[0].min(os.raw[1]).max(1e-30) / os.raw[0].max(os.raw[1]).max(1e-30))
                    .log10()) as f32;
            let kc = &mut self.kcov[bi];
            let p_prev = kc[0] + kc[1];
            for (c, r) in kc.iter_mut().zip(raw) {
                *c = a * *c + (1.0 - a) * r;
                if !c.is_finite() || c.abs() < 1e-30 {
                    *c = 0.0;
                }
            }
            let p_now = raw[0] + raw[1];
            let q2 = &mut self.kq2[bi];
            *q2 = a * a * *q2 + (1.0 - a) * (1.0 - a) * p_now * p_now;
            if !q2.is_finite() || *q2 < 1e-60 {
                *q2 = 0.0;
            }
            let (pl, pr) = (kc[0], kc[1]);
            if bi < nb && (pl + pr).is_finite() {
                pmax = pmax.max(pl + pr);
            }
            let n_eff = if *q2 > 0.0 {
                (pl + pr) * (pl + pr) / *q2
            } else {
                0.0
            };
            // Classifier onset share: this block's power vs the history, i.e. the larger
            // of the smoothed power and the previous block's (the one-pole alone lags a
            // sustained sound starting from silence by ~0.3 time constants: measured
            // 'onsets' for 20+ blocks at B = 64).
            let last = self.klast[bi];
            let p_ref = p_prev.max(last[0] + last[1]);
            self.klast[bi] = if p_now.is_finite() {
                [raw[0], raw[1]]
            } else {
                [0.0; 2]
            };
            let fr = if p_now > 1e-24 {
                let r_db = 10.0 * (p_now / p_ref.max(1e-30)).log10();
                ramp(r_db, KEEP_ONSET_DB, 2.0 * KEEP_ONSET_DB)
            } else {
                0.0
            };
            let fr = if fr.is_finite() { fr } else { 0.0 };
            // An onset spans two blocks (a burst straddling the block edge leaves only a
            // sliver in the first one: measured 14 % of a B = 64 burst relocated).
            let fr_now = fr;
            let fr = fr.max(self.kfr_last[bi]);
            self.kfr_last[bi] = fr_now;
            self.kfresh[bi] = fr;
            // One-channel onset (D-080): the fresh content rises in ONE channel only, the
            // other holds older (uncorrelated) content: a hard pan over a bed. Decided on
            // the broadband range (a lateral binaural source's far ear rises below ~3 kHz
            // even where a bed masks it higher up; a hard pan is one-channel in every band)
            // and confirmed by the next block (a binaural onset's far ear may arrive one
            // block late: ITD race, measured). Until confirmed, the keep target holds.
            let t = one_channel(&os);
            {
                let dg = &mut self.kdiag[bi];
                dg[8] = t.rs as f32;
                dg[9] = t.rw as f32;
                dg[10] = t.x as f32;
                dg[11] = f32::from(u8::from(self.tm_mute) + 2 * u8::from(self.tm_pend));
                dg[0] = self.tm_db as f32;
                dg[3] = t.mute_db as f32;
                dg[1] = self.tm_raw as f32;
            }
            let (one, one_now) = if bi == nb {
                // D-080: confirmed by the next block; a run that relied on a decaying tail
                // as the older content (D-181) must span KEEP_MUTE_SPAN_MS (ITD race, as the
                // frame-mute run: such tails make the test pass more often at B = 64).
                if t.one && self.kone_n > 0 {
                    self.kone_n = self.kone_n.saturating_add(1);
                    self.kone_tail |= t.tail;
                } else if t.one && fr > 0.0 {
                    (self.kone_n, self.kone_tail) = (1, t.tail);
                } else {
                    (self.kone_n, self.kone_tail) = (0, false);
                }
                let need = if self.kone_tail { self.kmute_need } else { 2 };
                let one_c = self.kone_n >= need;
                let one_new = self.kone_n > 0 && !one_c;
                // D-180 raw mute. (a) Frame run: an onset block whose louder channel
                // dominates by >= KEEP_MUTE_DB in the frame-mute range starts a run; every
                // following block at >= KEEP_MUTE_CONT_DB (same louder channel) extends it;
                // it is confirmed once it spans KEEP_MUTE_SPAN_MS (a binaural far ear may miss
                // the first block(s): ITD race). The run holds the keep weight. (b) Time-
                // domain window (`mute_window`): confirms without a hold, independent of B.
                // Either confirmation lasts while the louder channel's onset lasts.
                if t.onset
                    && self.kmute_n > 0
                    && t.s == self.kmute_s
                    && t.mute_db >= KEEP_MUTE_CONT_DB
                {
                    self.kmute_n = self.kmute_n.saturating_add(1);
                } else if t.onset && fr > 0.0 && t.mute_db >= KEEP_MUTE_DB {
                    (self.kmute_n, self.kmute_s) = (1, t.s);
                } else {
                    self.kmute_n = 0;
                }
                if self.tm_mute && !(t.onset && t.s == self.tm_ms) {
                    self.tm_mute = false;
                }
                let run_c = self.kmute_n >= self.kmute_need;
                let mute_c = run_c || self.tm_mute;
                let mute_p = self.kmute_n > 0 && !mute_c;
                ms = if run_c || mute_p {
                    self.kmute_s
                } else {
                    self.tm_ms
                };
                self.kdiag[bi][2] = f32::from(
                    u8::from(one_c)
                        + 2 * u8::from(run_c)
                        + 4 * u8::from(self.tm_mute)
                        + 8 * u8::from(mute_p)
                        + 16 * u8::from(one_new)
                        + 32 * u8::from(self.slow.mute),
                );

                bb_mute = (mute_c, mute_p);
                // Candidate start = the first block of a broadband onset (the window opens
                // up to a block later: the low-pass and detection lag).
                // A new broadband onset while a mute is still active (the binaural sound after
                // the shot) does not start a new candidate: the verdict belongs to the old one.
                bb_start = fr_now > 0.0 && !self.ktm_prev && !self.kmute_act;
                self.ktm_prev = fr_now > 0.0;
                self.kmute_act = mute_c || mute_p;
                self.kcand_age = if bb_start {
                    0
                } else {
                    self.kcand_age.saturating_add(1)
                };
                bb_one = one_c || mute_c;
                bb_one_now = (one_new || mute_p) && !bb_one;
                (bb_one, bb_one_now)
            } else {
                // A band follows a broadband decision where its own content agrees: the
                // D-080 test, or (raw mute) an onset of the same louder channel.
                // A confirmed mute covers the bands of the onset it tested; a band with a later
                // fresh onset (two or more blocks after the broadband onset began; the second
                // block is still the onset itself when it started late in a block) in which
                // the QUIETER channel rises too (>= KEEP_ONSET_DB) holds new
                // two-channel content the verdict never saw (e.g. a binaural HF sound right after
                // a hard-panned shot; a pan's own ERs raise the louder channel only): it leaves
                // the verdict until the next mute candidate starts (D-187).
                if bb_start {
                    self.kmute_band[bi] = true;
                } else if fr_now > 0.0 && t.rw >= KEEP_ONSET_DB && self.kcand_age >= 2 {
                    self.kmute_band[bi] = false;
                }
                let m = t.onset && t.s == ms;
                // Slow raw mute (D-195, opt-in): a band whose smoothed power is louder in the
                // verdict's channel follows it, except in a block with a fast onset in which the
                // quieter channel rises too, by about as much as the louder one (both ears of a
                // new source; the onset rules decide that block). Known limit (Opus review r1):
                // a binaural sound on the voice's side DURING the verdict is relocated with it.
                let ss = self.slow.s;
                let two = fr > 0.0
                    && t.rs >= KEEP_ONSET_DB
                    && t.rw >= KEEP_ONSET_DB
                    && t.rw >= t.rs - KEEP_ONSET_DB;
                self.kslow[bi] = self.slow.mute && !two && kc[ss] >= self.slow.band * kc[1 - ss];
                (
                    (bb_one && t.one) || (bb_mute.0 && m && self.kmute_band[bi]),
                    bb_one_now && (t.one || (bb_mute.1 && m && self.kmute_band[bi])),
                )
            };
            if bi < nb {
                let est = &mut self.est[bi];
                (est.k_rs, est.k_rw, est.k_imx) = (t.rs as f32, t.rw as f32, t.x as f32);
            }
            self.kneff[bi] = n_eff;
            // Raw frame real-positive (a pan's frame has Im = 0 to rounding): run length.
            // Frames far below the history (decay tails, -20 dB) do not count.
            let ft = os.raw[2].abs() + fim;
            let real = ft > 0.0
                && fim + (-os.raw[2]).max(0.0) <= KEEP_FRESH_PAN_Q * ft
                && p_now >= 0.01 * p_prev;
            self.kreal[bi] = if real {
                self.kreal[bi].saturating_add(1)
            } else {
                0
            };
            let (mut e, mut q, mut z, mut g, mut own) = (0.0, 0.0, 0.0, 0.0, 0.0);
            let (mut dre, mut dnu) = (0.0, 0.0);
            let mut fpan = false;
            if pl + pr > 1e-24 && pl.min(pr) > 1e-4 * pl.max(pr) && su > 0.0 {
                // Effective bin count (sum n)² / sum n²: narrowband content has few.
                let m = su * su / su2;
                let (c2, im2, rre) = (c2 / su, im2 / su, sre / su);
                let ne = n_eff.max(1.0);
                // Quadratic (unbiased) estimates. Incoherent content leaves E|C/n|² =
                // R/N (N effective frames, R = KEEP_NOISE_R the 2B-frame overlap factor),
                // half of it in Im; the coherent part adds γ². A rectified sum would hide a
                // coherent part below the noise (E|a + n| ≈ E|n| for a < σ: finding 2).
                let nc2 = (KEEP_NOISE_R / ne).min(0.95);
                let g2 = ((c2 - nc2) / (1.0 - nc2)).clamp(0.0, 1.0);
                let f2 = (0.5 * nc2 * (1.0 - g2)).max(1e-9);
                let floor = f2.sqrt();
                // Non-real coherence (RMS of the coherent Im) plus anti-phase Re beyond one
                // floor (the signed Re mean fluctuates more than floor/sqrt(m) on real noise).
                let nim = (im2 - f2).max(0.0).sqrt();
                let an = (-rre - floor).max(0.0);
                let nu = nim + an;
                // Non-real share of the COHERENT part: independent of the direct-to-
                // reverb ratio (finding 2).
                let tot = rre.abs() + nim;
                // Mixture veto (Stage 1 limit 3 kept): a band whose coherent content has a
                // real-positive mean (a pan part) but is not ONE coherent source (g well
                // below 1) holds a pan plus something else; it stays relocated. Single
                // binaural sources: g >= 0.74 (any Re, B = 128); binaural + bed: Re <= 0;
                // pan45 + binaural 150 (class 5): Re 0.1-0.5 at g 0.5-0.69 (measured).
                let mixed = ramp(rre, 0.1, 0.2) * ramp(1.0 - g2.sqrt(), 0.25, 0.4);
                (dre, dnu) = (rre, nu);
                q = if tot > 1e-12 { nu / tot } else { 0.0 };
                // Significance in noise standard deviations. Under no coherence the means
                // are chi-square: (Im C/n)² over m bins has m degrees of freedom, |C/n|² 2m;
                // Wilson-Hilferty makes the heavy small-m tail Gaussian (6-bin bands at
                // B = 64: a plain (x - 1)·sqrt(m/2) overstated z, measured false keeps).
                z = wilson_hilferty(im2 / f2, m).max(3.0 * an / floor);
                let zc = wilson_hilferty(c2 / nc2, 2.0 * m);
                own = ramp(zc, KEEP_Z_LO, KEEP_Z_HI);
                g = g2.sqrt();
                e = ramp(z, KEEP_Z_LO, KEEP_Z_HI)
                    * ramp(nu, p.keep_im_lo, p.keep_im_hi)
                    * ramp(q, p.keep_purity_lo, p.keep_purity_hi)
                    * (1.0 - mixed);
                if n_eff < KEEP_MIN_FRAMES {
                    // < 2 effective frames: the smoothed statistics decide nothing (one
                    // frame's |C|² equals P_L P_R for ANY content).
                    e = 0.0;
                    own = 0.0;
                }
                // Onset (finding 1): a fresh frame cannot tell coherent from uncorrelated
                // content (measured), only whether it is real-positive (a pan). Low
                // confidence falls toward passthrough: a fresh block that is not
                // provably panned is kept, until the statistics decide.
                let fre = os.raw[2];
                let ft = fre.abs() + fim;
                if fr > 0.0 && ft > 0.0 {
                    let qf = (fim + (-fre).max(0.0)) / ft;
                    // A fresh frame that IS real-positive is provably panned: relocate at
                    // once (measured: a pan burst 250 ms after a kept binaural burst was
                    // kept for its first 6 frames, i.e. most of its energy, at B = 256).
                    fpan = fr >= 0.5 && qf <= KEEP_FRESH_PAN_Q;
                    let ef = fr * ramp(qf, p.keep_purity_lo, p.keep_purity_hi);
                    if !one && ef.is_finite() && ef > e {
                        e = ef;
                        own = own.max(fr);
                    }
                }
                if !e.is_finite() || !own.is_finite() {
                    e = 0.0;
                    own = 0.0;
                }
            } else if pl + pr > 1e-24 {
                own = 1.0; // one-channel content (other side < -40 dB): a hard pan
            }
            // A confirmed one-channel onset is provably panned (D-080).
            fpan |= one;
            self.kdiag[bi][5] = self.kfresh[bi] as f32;
            self.kdiag[bi][6] = e as f32;
            self.kdiag[bi][7] = q as f32;
            self.kev[bi] = e;
            self.kown[bi] = own;
            self.kfpan[bi] = fpan;
            self.kfhold[bi] = one_now && !fpan;
            if bi < nb {
                let est = &mut self.est[bi];
                est.k_q = q as f32;
                est.k_z = z as f32;
                est.k_g = g as f32;
                est.k_re = dre as f32;
                est.k_nu = dnu as f32;
            }
        }
        // Per band: a band WITH significant coherent content of its own decides itself
        // (a real-positive pan part vetoes passthrough, whatever the other bands say); a
        // band without it (diffuse, or a weak part of a broadband source) follows the
        // broadband evidence by `keep_coupling`. Then a Schmitt trigger (hysteresis
        // `keep_hysteresis` around 0.5) sets a binary target and w slews toward it:
        // a steady partial w is a comb (finding 5). Onsets may switch in one block.
        let e_bb = self.kev[nb];
        let cpl = p.keep_coupling;
        let (on, off) = (0.5 + h, 0.5 - h);
        for bi in 0..nb {
            let pw = self.kcov[bi][0] + self.kcov[bi][1];
            let est = &mut self.est[bi];
            est.k_on = self.kfresh[bi] as f32;
            if pw.is_nan() || pw <= KEEP_EMPTY * pmax {
                est.k_e = 0.0;
                self.kpend[bi] = -1.0;
                continue; // (near-)empty band (< -40 dB re the loudest): hold
            }
            let o = self.kown[bi];
            let e = o * self.kev[bi] + cpl * (1.0 - o) * e_bb;
            est.k_e = e as f32;
            // A block held by an unconfirmed one-channel onset (D-080) left its decision
            // pending: it applies now unless the onset was confirmed (a pan).
            let pend = std::mem::replace(&mut self.kpend[bi], -1.0);
            let mut t = if pend >= 0.0 { pend } else { self.ktgt[bi] };
            if self.kfpan[bi] {
                t = 0.0;
            } else if self.kslow[bi] {
                // A slowly rising hard pan (D-195) whatever the steady statistics say.
                t = 0.0;
            } else if self.kreal[bi] >= KEEP_REAL_RUN {
                // The current content is provably panned whatever the (power-weighted,
                // possibly stale) history says (D-081).
                t = 0.0;
            } else if e >= on {
                t = 1.0;
            } else if e <= off && self.kneff[bi] >= KEEP_DECIDE_FRAMES {
                // With few effective frames evidence may only push toward keep.
                t = 0.0;
            }
            if self.kfhold[bi] && !self.kfpan[bi] {
                // Unconfirmed one-channel onset: target and weight hold (one block for D-080,
                // up to the run span for the frame-mute run, D-180). The onset share at the
                // hold's start is kept for the release.
                self.kpend[bi] = t;
                self.kpend_fr[bi] = if pend >= 0.0 {
                    self.kpend_fr[bi].max(self.kfresh[bi])
                } else {
                    self.kfresh[bi]
                };
                continue;
            }
            self.ktgt[bi] = t;
            let w = self.wkeep[bi] as f64;
            // A confirmed pan switches in one block (D-180: it may be confirmed after the
            // onset blocks); a released hold switches at the onset share its onset had.
            let mut st = self.kslew.max(self.kfresh[bi]);
            if pend >= 0.0 {
                st = st.max(self.kpend_fr[bi]);
            }
            if self.kfpan[bi] {
                st = 1.0;
            }
            if st >= 1.0 {
                est.k_on = 1.0;
            }
            self.wkeep[bi] = (w + (t - w).clamp(-st, st)) as f32;
        }
        if let Some(f) = self.forced_keep {
            self.wkeep.fill(f);
        }
        for (est, w) in self.est.iter_mut().zip(&self.wkeep) {
            est.w_keep = *w;
        }
    }

    /// Raw-mute window (D-180, see `KEEP_MUTE_DB`): low-pass both channels, sum low-band and
    /// broadband energies per `KEEP_MUTE_SUB`-sample sub-window; a sub-window whose low band
    /// rises `KEEP_MUTE_JUMP_DB` over its channel's recent level opens a window of
    /// `KEEP_MUTE_WIN_MS`; when it closes, the onset is a hard pan if the other channel's low
    /// band stayed `KEEP_MUTE_DB` below. Sets `tm_pend` (a window is open at the block end) and
    /// `tm_mute` / `kmute_s` (confirmed: held by `classify` while the louder channel's onset
    /// lasts). No allocation; ~30 flops per sample pair.
    fn mute_window(&mut self, in_l: &[f32], in_r: &[f32]) {
        let sub = KEEP_MUTE_SUB.min(in_l.len()).max(1);
        let (c, a) = (self.tm_c, self.tm_a);
        let jump = 10f64.powf(KEEP_MUTE_JUMP_DB / 10.0);
        let slow_on = self.params.keep_slow_mute;
        self.tm_db = 0.0;
        for (xl, xr) in in_l.chunks(sub).zip(in_r.chunks(sub)) {
            let (mut e, mut eb, mut ex) = ([0.0f64; 2], [0.0f64; 2], 0.0f64);
            for (&a0, &a1) in xl.iter().zip(xr) {
                let mut y = [0.0f64; 2];
                for (ch, x) in [a0, a1].into_iter().enumerate() {
                    let mut v = x as f64;
                    eb[ch] += v * v;
                    for (zs, cs) in self.tm_z[ch].iter_mut().zip(&c) {
                        let o = cs[0] * v + zs[0];
                        zs[0] = cs[1] * v - cs[3] * o + zs[1];
                        zs[1] = cs[2] * v - cs[4] * o;
                        v = o;
                    }
                    e[ch] += v * v;
                    y[ch] = v;
                    if slow_on {
                        self.slow.split(ch, v);
                    }
                }
                ex += y[0] * y[1];
            }
            for zs in self.tm_z.iter_mut().flatten() {
                if !(zs[0].is_finite() && zs[1].is_finite()) || zs[0].abs() + zs[1].abs() < 1e-30 {
                    *zs = [0.0; 2];
                }
            }
            // Ring of the last KEEP_MUTE_DET sub-windows (onset detection over ~1 ms: a
            // single 16-sample low-band sub-window of a bed fluctuates by > 10 dB).
            self.tm_ring.copy_within(1.., 0);
            self.tm_ring[KEEP_MUTE_DET - 1] = [e[0], e[1], eb[0], eb[1], ex];
            if slow_on {
                self.slow.push(e, ex, eb);
            }
            let sum = |ch: usize| self.tm_ring.iter().map(|r| r[ch]).sum::<f64>();
            let det = KEEP_MUTE_DET as f64;
            let s = if sum(0) >= sum(1) { 0 } else { 1 };
            // Onset: the last ~1 ms of one channel's low band >= KEEP_MUTE_JUMP_DB over its
            // level before them (or, inside an open window, over the window's mean: a new,
            // louder event restarts the window).
            let base = if self.tm_n > 0 {
                self.tm_e[s] / self.tm_n as f64
            } else {
                self.tm_lev[s].max(self.tm_ref[s])
            };
            let onset = sum(s) > 1e-20 * det * sub as f64 && sum(s) >= jump * det * base;
            if onset && (self.tm_n == 0 || s != self.tm_s || self.tm_n > KEEP_MUTE_DET as u32) {
                // Window starts with the detection sub-windows; a new onset voids the previous
                // window's verdict (it belonged to another event).
                (self.tm_n, self.tm_s) = (KEEP_MUTE_DET as u32, s);
                self.tm_mute = false;
                self.tm_e = [sum(0), sum(1)];
                self.tm_eb = sum(2 + s);
                self.tm_x = sum(4);
            } else if self.tm_n > 0 {
                self.tm_e[0] += e[0];
                self.tm_e[1] += e[1];
                self.tm_eb += eb[self.tm_s];
                self.tm_x += ex;
                self.tm_n += 1;
            }
            if self.tm_n >= self.tm_win {
                let (es, ew) = (self.tm_e[self.tm_s], self.tm_e[1 - self.tm_s]);
                let ew = inphase_residual(es, ew, self.tm_x);
                let dom = 10.0 * (es.max(1e-30) / ew).log10();
                let raw = 10.0 * (es.max(1e-30) / self.tm_e[1 - self.tm_s].max(1e-30)).log10();
                let lf =
                    es >= KEEP_MUTE_LF_SHARE * self.tm_eb && es > 0.0 && raw >= KEEP_MUTE_RAW_DB;
                self.tm_db = if lf { dom } else { -99.0 };
                self.tm_raw = raw;
                (self.tm_mute, self.tm_ms) = (lf && dom >= self.tm_gate, self.tm_s);
                // The closed window's mean is the reference for the next onset (its own
                // attack must not reopen a window while the level lags).
                // (the larger of the window's mean and its last ~1 ms: the low-pass rise and
                // the attack make the mean lag the level reached at the window's end).
                let nw = self.tm_n as f64;
                let det = KEEP_MUTE_DET as f64;
                self.tm_ref = [0, 1].map(|ch| {
                    let tail = self.tm_ring.iter().map(|r| r[ch]).sum::<f64>() / det;
                    (self.tm_e[ch] / nw).max(tail)
                });
                self.tm_n = 0;
            }
            // The level the jump is measured against lags the detection span.
            let old = self.tm_ring[0];
            for (ch, (l, r)) in self.tm_lev.iter_mut().zip(&mut self.tm_ref).enumerate() {
                *l = a * *l + (1.0 - a) * old[ch];
                *r *= a;
                if !l.is_finite() || *l < 1e-30 {
                    *l = 0.0;
                }
                if !r.is_finite() || *r < 1e-30 {
                    *r = 0.0;
                }
            }
        }
        self.tm_pend = self.tm_n > 0;
    }

    /// Test hook (crate-internal): force every band's keep weight in Auto mode.
    #[cfg(test)]
    pub(crate) fn force_keep(&mut self, w: Option<f32>) {
        self.forced_keep = w;
    }

    /// Level-preserving split per bin (band weights linearly interpolated between band
    /// centres, like every other gain): `keep = sqrt(w)·gain·e^{-jωd}·x`, and `x` is scaled
    /// in place to `a_p(w)·x` for the HRTF path (`KEEP_SPLIT_RHO`; power-complementary up
    /// to the expected cross term). Flat in w across bins of one band. No-op (bit-exact relocate path) when
    /// every band weight is 0. `all` = passthrough mode (w = 1 everywhere).
    fn split_keep(&mut self, all: bool) {
        self.keep_active = all || self.wkeep.iter().any(|&w| w > 0.0);
        if !self.keep_active {
            return;
        }
        let nb = self.wkeep.len();
        let [xl, xr] = &mut self.x;
        let [kl, kr] = &mut self.keep;
        for k in 0..xl.bins() {
            let wk = if all {
                1.0
            } else {
                let b0 = self.bin_band[k];
                let b1 = (b0 + 1).min(nb - 1);
                let (w0, w1) = (self.wkeep[b0], self.wkeep[b1]);
                (w0 + self.bin_t[k] * (w1 - w0)).clamp(0.0, 1.0)
            };
            let gk = wk.sqrt();
            let rho = KEEP_SPLIT_RHO;
            let gp = (-gk * rho + (wk * rho * rho + 1.0 - wk).max(0.0).sqrt()).max(0.0);
            let (cr, ci) = self.keep_rot[k];
            let (cr, ci) = (gk * cr, gk * ci);
            for (x, kk) in [(&mut *xl, &mut *kl), (&mut *xr, &mut *kr)] {
                let (re, im) = (x.re[k], x.im[k]);
                kk.re[k] = cr * re - ci * im;
                kk.im[k] = cr * im + ci * re;
                x.re[k] = gp * re;
                x.im[k] = gp * im;
            }
        }
    }

    /// Accumulated output spectra of the last block.
    pub fn acc(&self) -> &[Spectrum; 2] {
        &self.acc
    }

    fn analyse(&mut self) {
        let [xl, xr] = &self.x;
        let a = self.alpha;
        let mut all = [0.0f64; 3];
        // Fresh (this block) and smoothed-history (before this block) broadband power,
        // for the onset rule.
        let (mut raw_tr, mut prev_tr) = (0.0f64, 0.0f64);
        for (bi, cov) in self.cov.iter_mut().enumerate() {
            let (lo, hi) = (self.edges[bi], self.edges[bi + 1]);
            let mut raw = [0.0f64; 3];
            for k in lo..hi {
                let (lr, li, rr, ri) = (xl.re[k], xl.im[k], xr.re[k], xr.im[k]);
                raw[0] += (lr * lr + li * li) as f64;
                raw[1] += (rr * rr + ri * ri) as f64;
                raw[2] += (lr * rr + li * ri) as f64;
            }
            prev_tr += cov[0] + cov[1];
            raw_tr += raw[0] + raw[1];
            for (c, r) in cov.iter_mut().zip(raw) {
                *c = a * *c + (1.0 - a) * r;
                if !c.is_finite() || c.abs() < 1e-30 {
                    // Non-finite input must not poison the IIR state forever;
                    // tiny values are flushed to avoid denormals in long silence.
                    *c = 0.0;
                }
            }
            all[0] += cov[0];
            all[1] += cov[1];
            all[2] += cov[2];
        }
        let tr_all = all[0] + all[1];
        let n_all = if tr_all > 1e-24 {
            [all[0] / tr_all, all[1] / tr_all, all[2] / tr_all]
        } else {
            [0.5, 0.5, 0.0]
        };
        // Onset rule: a block whose fresh power jumps above the smoothed history gets
        // (blended toward) broadband estimates, i.e. gains flat across bins, so the onset
        // is not circularly aliased into the samples before it (module docs).
        let mut beta = self.params.band_coupling;
        self.onset = 0.0;
        if self.params.onset_db > 0.0 && raw_tr.is_finite() && raw_tr > 1e-24 {
            let r_db = 10.0 * (raw_tr / prev_tr.max(1e-30)).log10();
            let t = ((r_db - self.params.onset_db) / self.params.onset_ramp_db).clamp(0.0, 1.0);
            beta += (1.0 - beta) * t;
            self.onset = t as f32;
        }
        for (cov, est) in self.cov.iter().zip(self.est.iter_mut()) {
            let tr = cov[0] + cov[1];
            let n = if tr > 1e-24 {
                [cov[0] / tr, cov[1] / tr, cov[2] / tr]
            } else {
                n_all
            };
            let m = [
                (1.0 - beta) * n[0] + beta * n_all[0],
                (1.0 - beta) * n[1] + beta * n_all[1],
                (1.0 - beta) * n[2] + beta * n_all[2],
            ];
            let wk = est.w_keep;
            *est = solve_band(m[0], m[1], m[2], &self.params, self.step);
            est.w_keep = wk;
        }
    }

    /// Coefficients of one synthesis band from the (interpolated) band estimates: the same
    /// per-frequency law the per-bin path used (module docs), evaluated at the band centre.
    fn band_coef(&self, b0: usize, t: f32, keep: bool) -> SynCoef {
        let g = self.grid_fdls.len();
        let nb = self.est.len();
        let umax = (g - 1) as f32;
        let b1 = (b0 + 1).min(nb - 1);
        let (e0, e1) = (self.est[b0], self.est[b1]);
        let lerp = |p: f32, q: f32| p + t * (q - p);
        let gl = lerp(e0.g_l, e1.g_l);
        let gr = lerp(e0.g_r, e1.g_r);
        let mut w = lerp(e0.w, e1.w);
        // Interpolating two unit vectors shortens them; power complementarity needs
        // |g| = 1. (No-op for flat gains: the exact single-source path is unchanged.)
        let n2 = gl * gl + gr * gr;
        let (gl, gr) = if n2 > 1e-12 {
            let inv = 1.0 / n2.sqrt();
            (gl * inv, gr * inv)
        } else {
            w = 0.0;
            (gl, gr)
        };
        let u = lerp(e0.u, e1.u).clamp(0.0, umax);
        let j = (u.floor() as usize).min(g.saturating_sub(2));
        let mu = u - j as f32;
        // Power-preserving smoothstep pan between the bracketing grid sources (D-032),
        // normalised by the pair's broadband coherence (module docs).
        let (w0, w1) = {
            let ms = mu * mu * (3.0 - 2.0 * mu);
            let (a, b) = (1.0 - ms, ms);
            let rho = if g > 1 { self.pair_rho[j] } else { 1.0 };
            let n2 = a * a + b * b + 2.0 * a * b * rho;
            let inv = if n2 > 1e-12 { 1.0 / n2.sqrt() } else { 1.0 };
            (a * inv, b * inv)
        };
        let alpha = {
            let [all, arr, alr] = self.amb_pow[0];
            let a = gl * gl * all + gr * gr * arr + 2.0 * gl * gr * alr;
            let (c0, c1) = (self.grid_amb[j][0], self.grid_amb[(j + 1).min(g - 1)][0]);
            let cl = w0 * c0[0] + w1 * c1[0];
            let cr = w0 * c0[1] + w1 * c1[1];
            // Only positive correlation reduces the share: alpha <= sqrt(1-w²), and
            // alpha = 0 at w = 1 (single-source exactness).
            let c = (gl * cl + gr * cr).max(0.0);
            let one_m_w2 = (1.0 - w * w).max(0.0);
            let al = if a > 1e-12 {
                ((-w * c + (w * w * c * c + one_m_w2 * a * a).sqrt()) / a).clamp(0.0, 1.0)
            } else {
                one_m_w2.sqrt()
            };
            // Soft dead-zone: shares below ALPHA_DEAD (-40 dB) fade to 0 over one more
            // ALPHA_DEAD (continuous; power error <= 4 ALPHA_DEAD² = 0.002 dB).
            al * ((al - ALPHA_DEAD) / ALPHA_DEAD).clamp(0.0, 1.0)
        };
        // Upmix v2 split (D-035): kept share sqrt(wk), HRTF share a_p(wk) on the band input.
        let (gk, gp) = if keep {
            let wk = lerp(self.wkeep[b0], self.wkeep[b1]).clamp(0.0, 1.0);
            let gk = wk.sqrt();
            let rho = KEEP_SPLIT_RHO;
            let gp = (-gk * rho + (wk * rho * rho + 1.0 - wk).max(0.0).sqrt()).max(0.0);
            (gk, gp)
        } else {
            (0.0, 1.0)
        };
        let c = 1.0 - alpha;
        let (dl, dr) = (gp * w * gl, gp * w * gr);
        let w1 = if j + 1 < g { w1 } else { 0.0 };
        SynCoef {
            j,
            d: [[w0 * dl, w0 * dr], [w1 * dl, w1 * dr]],
            a: [
                [gp * (1.0 - c * gl * gl), -gp * c * gl * gr],
                [-gp * c * gr * gl, gp * (1.0 - c * gr * gr)],
            ],
            k: gk,
        }
    }

    /// Time-domain synthesis (D-140): split the engine input into causal bands, give each
    /// band its coefficients crossfaded sample by sample from the previous block's (a jump
    /// at onsets: the onset rule's share, or a classifier onset that moved a keep weight),
    /// and FFT each grid / ambience / kept feed as a TRUE time signal into its FDL. Every
    /// FDL entry is then the spectrum of a consistent `[previous, current]` frame of its
    /// feed, so each virtual source is an exact LTI convolution of a smoothly modulated
    /// signal: no per-bin (acausal, circular) gains, no gain step at the output block edge.
    /// Returns false on an FFT error.
    fn synthesise(&mut self, in_l: &[f32], in_r: &[f32], keep: bool) -> bool {
        let Some(mut sy) = self.syn.take() else {
            return false;
        };
        let b = self.fft.block();
        let g = self.grid_fdls.len();
        let ks = sy.coef_new.len();
        // New coefficients; the previous block's become the ramp start.
        std::mem::swap(&mut sy.coef_old, &mut sy.coef_new);
        let mut keep_moved = false;
        for i in 0..ks {
            let (b0, t) = sy.rep[i];
            let c = self.band_coef(b0, t, keep);
            keep_moved |= c.k != sy.coef_old[i].k;
            sy.coef_new[i] = c;
        }
        let mut s = self.onset;
        if keep_moved {
            let nb = self.est.len();
            s = s.max(self.kfresh[..nb].iter().fold(0.0f64, |m, v| m.max(*v)) as f32);
        }
        if std::mem::replace(&mut sy.fresh, false) {
            s = 1.0;
            sy.coef_old.copy_from_slice(&sy.coef_new);
        }
        let s = s.clamp(0.0, 1.0);
        let inv = (1.0 - s) / b as f32;
        for (i, r) in sy.ramp.iter_mut().enumerate() {
            *r = s + inv * (i + 1) as f32;
        }
        sy.ramp[b - 1] = 1.0;
        // Shift the feed frames.
        for (fr, nz) in sy.grid_fr.iter_mut().zip(sy.grid_nz.iter_mut()) {
            if nz.1 {
                fr.copy_within(b.., 0);
                fr[b..].fill(0.0);
            } else if nz.0 {
                fr[..b].fill(0.0);
            }
            *nz = (nz.1, false);
        }
        for fr in sy.amb_fr.iter_mut() {
            fr.copy_within(b.., 0);
            fr[b..].fill(0.0);
        }
        if sy.keep_nz.1 {
            for fr in sy.keep_fr.iter_mut() {
                fr.copy_within(b.., 0);
                fr[b..].fill(0.0);
            }
        } else if sy.keep_nz.0 {
            sy.keep_fr.iter_mut().for_each(|f| f[..b].fill(0.0));
        }
        sy.keep_nz = (sy.keep_nz.1, false);
        sy.bank.process([in_l, in_r]);
        let r = &sy.ramp[..];
        for i in 0..ks {
            let (o, n) = (sy.coef_old[i], sy.coef_new[i]);
            let (xl, xr) = (sy.bank.band(i, 0), sy.bank.band(i, 1));
            // Grid feeds touched by the old or the new coefficients (up to 4).
            let mut tg: [(usize, [f32; 2], [f32; 2]); 4] = [(usize::MAX, [0.0; 2], [0.0; 2]); 4];
            let mut nt = 0;
            for (src, which) in [(&o, 0usize), (&n, 1usize)] {
                for (q, dq) in src.d.iter().enumerate() {
                    if dq[0] == 0.0 && dq[1] == 0.0 {
                        continue;
                    }
                    let jj = src.j + q;
                    let pos = tg[..nt].iter().position(|e| e.0 == jj).unwrap_or_else(|| {
                        tg[nt].0 = jj;
                        nt += 1;
                        nt - 1
                    });
                    if which == 0 {
                        tg[pos].1 = *dq;
                    } else {
                        tg[pos].2 = *dq;
                    }
                }
            }
            for &(jj, co, cn) in &tg[..nt] {
                if jj < g {
                    mix_ramped(&mut sy.grid_fr[jj][b..], xl, xr, r, co, cn);
                    sy.grid_nz[jj].1 = true;
                }
            }
            for (fr, (co, cn)) in sy.amb_fr.iter_mut().zip(o.a.iter().zip(&n.a)) {
                mix_ramped(&mut fr[b..], xl, xr, r, *co, *cn);
            }
            if o.k != 0.0 || n.k != 0.0 {
                sy.keep_nz.1 = true;
                mix_ramped(&mut sy.keep_fr[0][b..], xl, xr, r, [o.k, 0.0], [n.k, 0.0]);
                mix_ramped(&mut sy.keep_fr[1][b..], xl, xr, r, [0.0, o.k], [0.0, n.k]);
            }
        }
        // Feeds -> FDLs.
        let bins = b + 1;
        let mut ok = true;
        for ((fdl, fr), nz) in self.grid_fdls.iter_mut().zip(&sy.grid_fr).zip(&sy.grid_nz) {
            if nz.0 || nz.1 {
                let slot = fdl.advance();
                ok &= self.fft.forward(fr, slot);
                fdl.set_newest_range(0, bins);
            } else {
                fdl.advance_clear();
            }
        }
        for (fdl, fr) in self.amb_fdls.iter_mut().zip(&sy.amb_fr) {
            let slot = fdl.advance();
            ok &= self.fft.forward(fr, slot);
            fdl.set_newest_range(0, bins);
        }
        // Kept path: 2B-frame spectra of the kept feed, delayed and level-calibrated.
        self.keep_active = sy.keep_nz.0 || sy.keep_nz.1;
        if self.keep_active {
            for (fr, kk) in sy.keep_fr.iter().zip(self.keep.iter_mut()) {
                ok &= self.fft.forward(fr, kk);
                for k in 0..bins {
                    let (cr, ci) = self.keep_rot[k];
                    let (re, im) = (kk.re[k], kk.im[k]);
                    kk.re[k] = cr * re - ci * im;
                    kk.im[k] = cr * im + ci * re;
                }
            }
        }
        self.syn = Some(sy);
        ok
    }

    /// One block of the `xfade` synthesis (D-200, see [`XfState`]); analysis and classifier
    /// are the `bin` path's, on the same frame spectrum (to rounding).
    fn process_xf(&mut self, in_l: &[f32], in_r: &[f32]) -> bool {
        let Some(mut xf) = self.xf.take() else {
            return false;
        };
        let mut ok = true;
        for (ch, inp) in [in_l, in_r].into_iter().enumerate() {
            let b = inp.len();
            xf.tmp[..b].copy_from_slice(inp);
            ok &= self.fft.forward(&xf.tmp, &mut xf.a_cur[ch]);
            let (p, c, x) = (&xf.a_prev[ch], &xf.a_cur[ch], &mut self.x[ch]);
            let n = x.bins();
            let (pr, pi, cr, ci) = (&p.re[..n], &p.im[..n], &c.re[..n], &c.im[..n]);
            for (k, (xr, xi)) in x.re.iter_mut().zip(x.im.iter_mut()).enumerate() {
                if k & 1 == 0 {
                    *xr = pr[k] + cr[k];
                    *xi = pi[k] + ci[k];
                } else {
                    *xr = pr[k] - cr[k];
                    *xi = pi[k] - ci[k];
                }
            }
        }
        self.acc[0].clear();
        self.acc[1].clear();
        let keep = self.params.mode == UpmixMode::Auto;
        self.analyse();
        if keep {
            self.mute_window(in_l, in_r);
            self.classify();
        }
        // Ramp start: the onset rule's share (a jump at onsets, as in `bank`), or the
        // classifier onset share when a keep weight moved.
        let nb = self.est.len();
        let mut s = self.onset;
        if keep && self.wkeep != xf.wk_prev {
            s = s.max(self.kfresh[..nb].iter().fold(0.0f64, |m, v| m.max(*v)) as f32);
        }
        xf.wk_prev.copy_from_slice(&self.wkeep);
        let s = s.clamp(0.0, 1.0);
        for ch in 0..2 {
            ramp_split(
                &xf.a_cur[ch],
                &mut xf.u_cur[ch],
                &mut xf.v_cur[ch],
                xf.rot,
                s,
            );
        }
        // This block's coefficients into the ring (all three on the first block).
        xf.head = (xf.head + 1) % 3;
        let h = xf.head;
        let bins = self.x[0].bins();
        for k in 0..bins {
            xf.coef[h][k] = self.bin_coef(k, keep);
        }
        if std::mem::replace(&mut xf.fresh, false) {
            for k in 0..bins {
                let c = xf.coef[h][k];
                xf.coef[(h + 1) % 3][k] = c;
                xf.coef[(h + 2) % 3][k] = c;
            }
        }
        self.xf_feeds(&xf, keep);
        // This block becomes the previous one (Vec swaps, no allocation).
        std::mem::swap(&mut xf.a_prev, &mut xf.a_cur);
        std::mem::swap(&mut xf.u_prev, &mut xf.u_cur);
        std::mem::swap(&mut xf.v_prev, &mut xf.v_cur);
        self.xf = Some(xf);
        self.mac_all();
        if !ok {
            self.fault = true;
            self.acc[0].clear();
            self.acc[1].clear();
            self.keep_active = false;
        }
        ok
    }

    /// Per-bin coefficients of bin `k` (`xfade`): the `build_feeds` / `split_keep` law, the
    /// HRTF share `a_p(w_keep)` folded into the grid and ambience coefficients.
    fn bin_coef(&self, k: usize, keep: bool) -> BinCoef {
        let g = self.grid_fdls.len();
        let umax = (g - 1) as f32;
        let nb = self.est.len();
        let b0 = self.bin_band[k];
        let b1 = (b0 + 1).min(nb - 1);
        let t = self.bin_t[k];
        let (e0, e1) = (self.est[b0], self.est[b1]);
        let lerp = |p: f32, q: f32| p + t * (q - p);
        let gl = lerp(e0.g_l, e1.g_l);
        let gr = lerp(e0.g_r, e1.g_r);
        let mut w = lerp(e0.w, e1.w);
        let n2 = gl * gl + gr * gr;
        let (gl, gr) = if n2 > 1e-12 {
            let inv = 1.0 / n2.sqrt();
            (gl * inv, gr * inv)
        } else {
            w = 0.0;
            (gl, gr)
        };
        let u = lerp(e0.u, e1.u).clamp(0.0, umax);
        let j = (u.floor() as usize).min(g.saturating_sub(2));
        let mu = u - j as f32;
        let (w0, w1) = {
            let ms = mu * mu * (3.0 - 2.0 * mu);
            let (a, b) = (1.0 - ms, ms);
            let rho = if g > 1 { self.pair_rho[j] } else { 1.0 };
            let n2 = a * a + b * b + 2.0 * a * b * rho;
            let inv = if n2 > 1e-12 { 1.0 / n2.sqrt() } else { 1.0 };
            (a * inv, b * inv)
        };
        let alpha = {
            let [all, arr, alr] = self.amb_pow[k];
            let a = gl * gl * all + gr * gr * arr + 2.0 * gl * gr * alr;
            let (c0, c1) = (self.grid_amb[j][k], self.grid_amb[(j + 1).min(g - 1)][k]);
            let cl = w0 * c0[0] + w1 * c1[0];
            let cr = w0 * c0[1] + w1 * c1[1];
            let c = (gl * cl + gr * cr).max(0.0);
            let one_m_w2 = (1.0 - w * w).max(0.0);
            let al = if a > 1e-12 {
                ((-w * c + (w * w * c * c + one_m_w2 * a * a).sqrt()) / a).clamp(0.0, 1.0)
            } else {
                one_m_w2.sqrt()
            };
            al * ((al - ALPHA_DEAD) / ALPHA_DEAD).clamp(0.0, 1.0)
        };
        let (gk, gp) = if keep {
            let wk = lerp(self.wkeep[b0], self.wkeep[b1]).clamp(0.0, 1.0);
            let gk = wk.sqrt();
            let rho = KEEP_SPLIT_RHO;
            let gp = (-gk * rho + (wk * rho * rho + 1.0 - wk).max(0.0).sqrt()).max(0.0);
            (gk, gp)
        } else {
            (0.0, 1.0)
        };
        let c = 1.0 - alpha;
        let d = gp * w;
        let w0 = if w0 > 0.0 { w0 } else { 0.0 };
        let w1 = if w1 > 0.0 && j + 1 < g { w1 } else { 0.0 };
        BinCoef {
            j: j as u32,
            g: [w0 * d * gl, w0 * d * gr, w1 * d * gl, w1 * d * gr],
            m: [
                gp * (1.0 - c * gl * gl),
                -gp * c * gl * gr,
                gp * (1.0 - c * gr * gr),
            ],
            k: gk,
        }
    }

    /// Feed / kept frames of this block from the three coefficient sets (see [`XfState`]).
    fn xf_feeds(&mut self, xf: &XfState, keep: bool) {
        let g = self.grid_fdls.len();
        let bins = self.x[0].bins();
        for (fdl, t) in self.grid_fdls.iter_mut().zip(self.touch.iter_mut()) {
            fdl.advance_clear();
            *t = (usize::MAX, 0);
        }
        self.amb_fdls[0].advance_clear();
        self.amb_fdls[1].advance_clear();
        let h = xf.head;
        let sets = [&xf.coef[(h + 1) % 3], &xf.coef[(h + 2) % 3], &xf.coef[h]];
        let [upl, upr] = &xf.u_prev;
        let [vpl, vpr] = &xf.v_prev;
        let [ucl, ucr] = &xf.u_cur;
        let [vcl, vcr] = &xf.v_cur;
        let mut kany = false;
        for k in 0..bins {
            // Segment spectra (L re, L im, R re, R im) for the gains of blocks n-2, n-1, n.
            let seg = if k & 1 == 0 {
                [
                    [upl.re[k], upl.im[k], upr.re[k], upr.im[k]],
                    [
                        vpl.re[k] + ucl.re[k],
                        vpl.im[k] + ucl.im[k],
                        vpr.re[k] + ucr.re[k],
                        vpr.im[k] + ucr.im[k],
                    ],
                    [vcl.re[k], vcl.im[k], vcr.re[k], vcr.im[k]],
                ]
            } else {
                [
                    [upl.re[k], upl.im[k], upr.re[k], upr.im[k]],
                    [
                        vpl.re[k] - ucl.re[k],
                        vpl.im[k] - ucl.im[k],
                        vpr.re[k] - ucr.re[k],
                        vpr.im[k] - ucr.im[k],
                    ],
                    [-vcl.re[k], -vcl.im[k], -vcr.re[k], -vcr.im[k]],
                ]
            };
            let mut amb = [0.0f32; 4];
            let mut kp = [0.0f32; 4];
            for (set, [lr, li, rr, ri]) in sets.iter().zip(seg) {
                let c = set[k];
                amb[0] += c.m[0] * lr + c.m[1] * rr;
                amb[1] += c.m[0] * li + c.m[1] * ri;
                amb[2] += c.m[1] * lr + c.m[2] * rr;
                amb[3] += c.m[1] * li + c.m[2] * ri;
                kp[0] += c.k * lr;
                kp[1] += c.k * li;
                kp[2] += c.k * rr;
                kp[3] += c.k * ri;
                let j = c.j as usize;
                for (q, (a, bb)) in [(c.g[0], c.g[1]), (c.g[2], c.g[3])].into_iter().enumerate() {
                    let jj = j + q;
                    if (a == 0.0 && bb == 0.0) || jj >= g {
                        continue;
                    }
                    let sp = self.grid_fdls[jj].newest_mut();
                    sp.re[k] += a * lr + bb * rr;
                    sp.im[k] += a * li + bb * ri;
                    let tch = &mut self.touch[jj];
                    tch.0 = tch.0.min(k);
                    tch.1 = k + 1;
                }
            }
            for (fdl, (re, im)) in self
                .amb_fdls
                .iter_mut()
                .zip([(amb[0], amb[1]), (amb[2], amb[3])])
            {
                let sp = fdl.newest_mut();
                sp.re[k] = re;
                sp.im[k] = im;
            }
            if keep {
                kany |= kp != [0.0; 4];
                let (cr, ci) = self.keep_rot[k];
                self.keep[0].re[k] = cr * kp[0] - ci * kp[1];
                self.keep[0].im[k] = cr * kp[1] + ci * kp[0];
                self.keep[1].re[k] = cr * kp[2] - ci * kp[3];
                self.keep[1].im[k] = cr * kp[3] + ci * kp[2];
            }
        }
        for (fdl, t) in self.grid_fdls.iter_mut().zip(&self.touch) {
            if t.0 < t.1 {
                fdl.set_newest_range(t.0, t.1);
            } else {
                fdl.set_newest_range(0, 0);
            }
        }
        self.amb_fdls[0].set_newest_range(0, bins);
        self.amb_fdls[1].set_newest_range(0, bins);
        self.keep_active = keep && kany;
    }

    fn build_feeds(&mut self) {
        let g = self.grid_fdls.len();
        let bins = self.x[0].bins();
        let umax = (g - 1) as f32;
        for (fdl, t) in self.grid_fdls.iter_mut().zip(self.touch.iter_mut()) {
            fdl.advance_clear();
            *t = (usize::MAX, 0);
        }
        self.amb_fdls[0].advance_clear();
        self.amb_fdls[1].advance_clear();
        let nb = self.est.len();
        let [xl, xr] = &self.x;
        for k in 0..bins {
            let b0 = self.bin_band[k];
            let b1 = (b0 + 1).min(nb - 1);
            let t = self.bin_t[k];
            let (e0, e1) = (self.est[b0], self.est[b1]);
            let lerp = |p: f32, q: f32| p + t * (q - p);
            let gl = lerp(e0.g_l, e1.g_l);
            let gr = lerp(e0.g_r, e1.g_r);
            let mut w = lerp(e0.w, e1.w);
            // Interpolating two unit vectors shortens them; power complementarity needs
            // |g| = 1. (No-op for flat gains: the exact single-source path is unchanged.)
            let n2 = gl * gl + gr * gr;
            let (gl, gr) = if n2 > 1e-12 {
                let inv = 1.0 / n2.sqrt();
                (gl * inv, gr * inv)
            } else {
                w = 0.0;
                (gl, gr)
            };
            let u = lerp(e0.u, e1.u).clamp(0.0, umax);
            let (lr, li, rr, ri) = (xl.re[k], xl.im[k], xr.re[k], xr.im[k]);
            // Projection on g, direct part, level-preserving ambient share α (module docs).
            let pr = gl * lr + gr * rr;
            let pi = gl * li + gr * ri;
            let sr = w * pr;
            let si = w * pi;
            let j = (u.floor() as usize).min(g.saturating_sub(2));
            let mu = u - j as f32;
            // Power-preserving pan between the two bracketing grid sources: amplitude
            // weights (1-mu, mu) normalised by the pair's broadband (pink-weighted)
            // coherence. Identity at mu = 0 or 1 (on-grid sources untouched), and FLAT
            // across bins: a per-bin normalisation (coherence ~1 below 2 kHz, ~0 above)
            // made the gains frequency-dependent and measured -36.6 dB spurious on a
            // moving sine at B=64 (circular aliasing) vs -46 dB with this one.
            // Round 3 (D-032): the pan position goes through a smoothstep (zero slope at
            // the grid points), so a moving source's normalised gains have no slope kink
            // at every grid crossing. Weighted (200 Hz-12 kHz) moving-pan spurious
            // -44.6/-44.2/-42.3 -> -54.3/-49.5/-43.9 dB at B=64/128/256. Same endpoints
            // and midpoint; static levels unchanged (the in-cell level extremes are the
            // same, only reached at other positions inside the cell).
            let (w0, w1) = {
                let ms = mu * mu * (3.0 - 2.0 * mu);
                let (a, b) = (1.0 - ms, ms);
                let rho = if g > 1 { self.pair_rho[j] } else { 1.0 };
                let n2 = a * a + b * b + 2.0 * a * b * rho;
                let inv = if n2 > 1e-12 { 1.0 / n2.sqrt() } else { 1.0 };
                (a * inv, b * inv)
            };
            let alpha = {
                let [all, arr, alr] = self.amb_pow[k];
                let a = gl * gl * all + gr * gr * arr + 2.0 * gl * gr * alr;
                let (c0, c1) = (self.grid_amb[j][k], self.grid_amb[(j + 1).min(g - 1)][k]);
                let cl = w0 * c0[0] + w1 * c1[0];
                let cr = w0 * c0[1] + w1 * c1[1];
                // Only positive correlation reduces the share: alpha <= sqrt(1-w²), and
                // alpha = 0 at w = 1 (single-source exactness).
                let c = (gl * cl + gr * cr).max(0.0);
                let one_m_w2 = (1.0 - w * w).max(0.0);
                let al = if a > 1e-12 {
                    ((-w * c + (w * w * c * c + one_m_w2 * a * a).sqrt()) / a).clamp(0.0, 1.0)
                } else {
                    one_m_w2.sqrt()
                };
                // Soft dead-zone: alpha ~ sqrt(1 - w) near w = 1, so a -54 dB smoother
                // remnant would leave a -50 dB ambient copy of a click. Shares below
                // ALPHA_DEAD (-40 dB) fade to 0 over one more ALPHA_DEAD (continuous;
                // power error <= 4 ALPHA_DEAD² = 0.002 dB).
                al * ((al - ALPHA_DEAD) / ALPHA_DEAD).clamp(0.0, 1.0)
            };
            let c = 1.0 - alpha;
            let amb = [
                (lr - c * gl * pr, li - c * gl * pi),
                (rr - c * gr * pr, ri - c * gr * pi),
            ];
            for (fdl, (ar, ai)) in self.amb_fdls.iter_mut().zip(amb) {
                let s = fdl.newest_mut();
                s.re[k] = ar;
                s.im[k] = ai;
            }
            if sr == 0.0 && si == 0.0 {
                continue;
            }
            for (jj, wt) in [(j, w0), (j + 1, w1)] {
                if wt <= 0.0 || jj >= g {
                    continue;
                }
                let s = self.grid_fdls[jj].newest_mut();
                s.re[k] += wt * sr;
                s.im[k] += wt * si;
                let tch = &mut self.touch[jj];
                tch.0 = tch.0.min(k);
                tch.1 = k + 1;
            }
        }
        for (fdl, t) in self.grid_fdls.iter_mut().zip(&self.touch) {
            if t.0 < t.1 {
                fdl.set_newest_range(t.0, t.1);
            } else {
                fdl.set_newest_range(0, 0);
            }
        }
        self.amb_fdls[0].set_newest_range(0, bins);
        self.amb_fdls[1].set_newest_range(0, bins);
    }

    fn fail(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        self.fault = true;
        out_l.fill(0.0);
        out_r.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ramp_split` (D-200) equals the FFT of the ramped zero-padded block, for a plain and
    /// a jumped ramp.
    #[test]
    fn xfade_ramp_split_is_exact() {
        let b = 64;
        let mut fft = BlockFft::new(b).unwrap();
        let x: Vec<f32> = (0..b)
            .map(|i| ((i * 37 % 23) as f32 - 11.0) / 11.0 + (0.3 * i as f32).sin())
            .collect();
        let mut fr = vec![0.0f32; 2 * b];
        fr[..b].copy_from_slice(&x);
        let mut a = Spectrum::zeros(b + 1);
        assert!(fft.forward(&fr, &mut a));
        for s in [0.0f32, 0.4, 1.0] {
            let (mut u, mut v) = (Spectrum::zeros(b + 1), Spectrum::zeros(b + 1));
            let th = std::f64::consts::PI / b as f64;
            ramp_split(&a, &mut u, &mut v, (th.cos() as f32, th.sin() as f32), s);
            for (i, f) in fr[..b].iter_mut().enumerate() {
                let c = 0.5 - 0.5 * (std::f64::consts::PI * (i + 1) as f64 / b as f64).cos();
                *f = x[i] * (s as f64 + (1.0 - s as f64) * c) as f32;
            }
            let mut want = Spectrum::zeros(b + 1);
            assert!(fft.forward(&fr, &mut want));
            let mut err = 0.0f32;
            for k in 0..=b {
                err = err
                    .max((v.re[k] - want.re[k]).abs())
                    .max((v.im[k] - want.im[k]).abs())
                    .max((u.re[k] + v.re[k] - a.re[k]).abs())
                    .max((u.im[k] + v.im[k] - a.im[k]).abs());
            }
            assert!(err < 1e-4, "s={s}: max error {err}");
        }
    }

    #[test]
    fn solve_band_pan_law_inverse() {
        let p = UpmixParams::default();
        // Pure amplitude-panned source, constant-power law, no ambience.
        for i in 0..=18 {
            let phi = i as f64 / 18.0 * std::f64::consts::FRAC_PI_2;
            let (gl, gr) = (phi.cos(), phi.sin());
            let e = solve_band(gl * gl, gr * gr, gl * gr, &p, 5.0);
            let theta = e.u as f64 * 5.0 - 90.0;
            let want = 90.0 * pan_image(1.0 - 4.0 * phi / std::f64::consts::PI, p.pan_center);
            assert!((theta - want).abs() < 1e-3, "phi {phi}: {theta} vs {want}");
            // pan_center = 1 is the pre-D-240 law, exactly (same f64 expression value).
            let p1 = UpmixParams {
                pan_center: 1.0,
                ..p
            };
            let e1 = solve_band(gl * gl, gr * gr, gl * gr, &p1, 5.0);
            let old = 90.0 * (1.0 - 4.0 * phi / std::f64::consts::PI);
            assert_eq!(e1.u, ((old + 90.0) / 5.0) as f32);
            assert!((e.w - 1.0).abs() < 1e-5);
            assert!((e.g_l as f64 - gl).abs() < 1e-5 && (e.g_r as f64 - gr).abs() < 1e-5);
        }
        // Equal-power uncorrelated: fully ambient.
        let e = solve_band(0.5, 0.5, 0.0, &p, 5.0);
        assert_eq!(e.w, 0.0);
        // Anti-phase equal: fully ambient.
        let e = solve_band(0.5, 0.5, -0.5, &p, 5.0);
        assert!(e.w.abs() < 1e-6);
    }

    /// D-240: the pan image law is odd, strictly increasing, fixed at 0 / ±1, has centre slope
    /// `c`, never exceeds the pre-D-240 law in magnitude, and its inverse is exact.
    #[test]
    fn pan_image_law_shape_and_inverse() {
        for &c in &[0.05, 0.25, 0.5, 0.75, 1.0] {
            assert_eq!(pan_image(0.0, c), 0.0);
            assert!((pan_image(1.0, c) - 1.0).abs() < 1e-15);
            assert!((pan_image(1e-6, c) / 1e-6 - c).abs() < 1e-9);
            let mut prev = -1.0 - 1e-9;
            for i in 0..=2000 {
                let t = -1.0 + i as f64 / 1000.0;
                let h = pan_image(t, c);
                assert!(h > prev, "c {c} t {t}: not increasing");
                assert_eq!(h, -pan_image(-t, c), "c {c} t {t}: not odd");
                assert!(
                    h.abs() <= t.abs() + 1e-15,
                    "c {c} t {t}: wider than the old law"
                );
                let back = pan_image_inv(h, c);
                assert!((back - t).abs() < 1e-12, "c {c} t {t}: inverse {back}");
                prev = h;
            }
            assert_eq!(pan_image_inv(1.0, c), 1.0);
            assert_eq!(pan_image_inv(-1.0, c), -1.0);
            assert_eq!(pan_image_inv(0.0, c), 0.0);
        }
        // c = 1: identity, exactly (the pre-D-240 law is bit-identical).
        for i in 0..=2000 {
            let t = -1.0 + i as f64 / 1000.0;
            assert_eq!(pan_image(t, 1.0), t);
            assert_eq!(pan_image_inv(t, 1.0), t);
        }
        // Default: a 5 dB level difference lands near 17.5 deg (was 31.3), 10 dB near 37.7
        // (was 54.9), 30 dB within 4 deg of the old law.
        let az = |db: f64, c: f64| {
            let phi = (10f64.powf(-db / 20.0)).atan();
            90.0 * pan_image(1.0 - 4.0 * phi / std::f64::consts::PI, c)
        };
        let c = UpmixParams::default().pan_center;
        assert!((az(5.0, c) - 17.5).abs() < 0.2 && (az(5.0, 1.0) - 31.3).abs() < 0.1);
        assert!((az(10.0, c) - 37.7).abs() < 0.2 && (az(10.0, 1.0) - 54.9).abs() < 0.1);
        assert!(az(30.0, 1.0) - az(30.0, c) < 4.0);
    }

    #[test]
    fn bands_cover_all_bins() {
        for &b in &[64usize, 128, 256] {
            let e = band_edges(b + 1, 48000.0, 20);
            assert_eq!(e[0], 0);
            assert_eq!(*e.last().unwrap(), b + 1);
            assert!(e.windows(2).all(|w| w[1] > w[0]));
        }
    }
}
